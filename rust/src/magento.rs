//! Resolves Magento 1 class aliases, e.g. "cms/block_edit" is "Mage_Cms_Block_Block_Edit",
//! as "<cms><class>Mage_Cms_Block</class></cms>" is in a config.xml.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::finder::read_file;

static CLASS_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u)<(\w+)>\s*<class>\s*(\w+)\s*</class>").expect("pattern is valid")
});

static ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u)[A-Za-z]\w*/\w+").expect("pattern is valid"));

/// Class prefixes with their alias groups, from one config.
pub fn read_prefixes(path: &Path) -> Result<Vec<(String, String)>, String> {
    if path.extension().is_none_or(|extension| extension != "xml") {
        return Ok(Vec::new());
    }

    Ok(find_prefixes(&read_file(path)?))
}

fn find_prefixes(contents: &[u8]) -> Vec<(String, String)> {
    let to_string = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();

    CLASS_PREFIX
        .captures_iter(contents)
        .map(|captures| {
            let (_, [group, prefix]) = captures.extract();
            (to_string(prefix), to_string(group).to_lowercase())
        })
        .collect()
}

/// Lowercase aliases of the classes, each with its class name.
pub fn aliases<'a>(
    class_names: &'a HashSet<String>,
    prefixes: &HashMap<String, HashSet<String>>,
) -> HashMap<String, HashSet<&'a String>> {
    let mut aliases: HashMap<String, HashSet<&String>> = HashMap::new();
    for class_name in class_names {
        for (index, _) in class_name.match_indices('_') {
            let name = class_name[index + 1..].to_lowercase();
            for group in prefixes.get(&class_name[..index]).into_iter().flatten() {
                // a resource model is mostly called by the alias of its model, a collection too
                for group in [group, group.trim_end_matches("_resource")] {
                    for name in [&name, name.trim_end_matches("_collection")] {
                        aliases
                            .entry(format!("{group}/{name}"))
                            .or_default()
                            .insert(class_name);
                    }
                }
            }
        }
    }

    aliases
}

/// Names of the classes called by an alias in the file.
pub fn read(
    path: &Path,
    aliases: &HashMap<String, HashSet<&String>>,
) -> Result<Vec<String>, String> {
    Ok(find(&read_file(path)?, aliases))
}

fn find(contents: &[u8], aliases: &HashMap<String, HashSet<&String>>) -> Vec<String> {
    ALIAS
        .find_iter(contents)
        .map(|alias| String::from_utf8_lossy(alias.as_bytes()).to_lowercase())
        .filter_map(|alias| aliases.get(&alias))
        .flatten()
        .map(ToString::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_classes_by_alias() {
        let config = b"<blocks><cms><class>Mage_Cms_Block</class></cms></blocks>
            <models><cms><class>Mage_Cms_Model</class></cms>
            <cms_resource> <class>Mage_Cms_Model_Resource</class></cms_resource></models>";
        let mut prefixes: HashMap<String, HashSet<String>> = HashMap::new();
        for (prefix, group) in find_prefixes(config) {
            prefixes.entry(prefix).or_default().insert(group);
        }

        let class_names: HashSet<String> = [
            "Mage_Cms_Block_Page_Edit",
            "Mage_Cms_Model_Resource_Page",
            "Mage_Cms_Model_Resource_Page_Collection",
            "Other_Cms_Block_Page_Edit",
        ]
        .map(ToString::to_string)
        .into();
        let aliases = aliases(&class_names, &prefixes);

        for (contents, expected) in [
            (
                "$layout->createBlock('cms/page_edit');",
                vec!["Mage_Cms_Block_Page_Edit"],
            ),
            (
                "$this->_init('cms/page');",
                vec![
                    "Mage_Cms_Model_Resource_Page",
                    "Mage_Cms_Model_Resource_Page_Collection",
                ],
            ),
            ("<block type=\"cms/page_editor\" />", vec![]),
            ("'other/page_edit'", vec![]),
        ] {
            let mut names = find(contents.as_bytes(), &aliases);
            names.sort_unstable();
            assert_eq!(names, expected, "{contents}");
        }
    }
}
