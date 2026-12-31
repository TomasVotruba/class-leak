//! Finds class names in configs and templates, e.g. "services.yaml" or "layout.xml".

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::finder::read_file;

pub const EXTENSIONS: [&str; 9] = [
    "xml", "yaml", "yml", "neon", "json", "twig", "latte", "phtml", "tpl",
];

/// Separators are escaped in JSON and double-quoted YAML.
static CLASS_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u)[A-Za-z_]\w*(?:\\{1,2}\w+)*").expect("pattern is valid"));

/// A baseline lists classes with errors, that is no usage.
pub fn is_source(path: &Path) -> bool {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();

    !file_name.contains("baseline") && !path.iter().any(|part| part == "node_modules")
}

pub fn is_blade(path: &Path) -> bool {
    path.to_string_lossy().ends_with(".blade.php")
}

/// Which of the class names are in the file.
pub fn read(path: &Path, class_names: &HashSet<String>) -> Result<Vec<String>, String> {
    Ok(find(&read_file(path)?, class_names))
}

fn find(contents: &[u8], class_names: &HashSet<String>) -> Vec<String> {
    CLASS_NAME
        .find_iter(contents)
        .map(|name| String::from_utf8_lossy(name.as_bytes()).replace(r"\\", r"\"))
        .filter(|name| class_names.contains(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_whole_names_only() {
        let class_names = HashSet::from([r"App\Mailer".to_string(), "Mage_Cms_Block".to_string()]);

        for (contents, expected) in [
            (r"    App\Mailer: ~", vec![r"App\Mailer"]),
            (r#"{"class": "\\App\\Mailer"}"#, vec![r"App\Mailer"]),
            (r"factory: ['App\Mailer', 'create']", vec![r"App\Mailer"]),
            (r"App\Mailer::send", vec![r"App\Mailer"]),
            ("<class>Mage_Cms_Block</class>", vec!["Mage_Cms_Block"]),
            (r"App\Mailer\Smtp and Other\App\Mailer", vec![]),
            ("Mage_Cms_Block_Page", vec![]),
        ] {
            assert_eq!(
                find(contents.as_bytes(), &class_names),
                expected,
                "{contents}"
            );
        }
    }

    #[test]
    fn ignores_baseline_and_node_modules() {
        assert!(is_source(Path::new("config/services.yaml")));
        assert!(!is_source(Path::new("phpstan-baseline.neon")));
        assert!(!is_source(Path::new("node_modules/some/package.json")));
    }
}
