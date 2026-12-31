//! Declared parents of the scanned classes.

use std::collections::{HashMap, HashSet};

use regex::Regex;

/// Class name to its direct parent class, interfaces included.
#[derive(Default)]
pub struct Hierarchy(HashMap<String, Vec<String>>);

impl Hierarchy {
    pub fn add(&mut self, class_name: String, parent_names: Vec<String>) {
        self.0.insert(class_name, parent_names);
    }

    pub fn parents(&self, class_name: &str) -> &[String] {
        self.0.get(class_name).map_or(&[], Vec::as_slice)
    }

    /// Whether the type or any of its ancestors is one of the names, or the type matches a glob.
    pub fn is_any_of(&self, type_name: &str, names: &NameMatcher) -> bool {
        if names.globs.iter().any(|glob| glob.is_match(type_name)) {
            return true;
        }

        let mut visited_names = HashSet::new();
        let mut names_to_visit = vec![type_name];
        while let Some(name) = names_to_visit.pop() {
            if !visited_names.insert(name) {
                continue;
            }
            if names.exact.contains(name) {
                return true;
            }
            names_to_visit.extend(self.0.get(name).into_iter().flatten().map(String::as_str));
        }

        false
    }
}

/// Class names, or globs with "*" and "?".
pub struct NameMatcher {
    exact: HashSet<String>,
    globs: Vec<Regex>,
}

impl NameMatcher {
    pub fn new(names: &[String], default_names: &[&str]) -> Self {
        let (globs, exact): (Vec<&str>, Vec<&str>) = names
            .iter()
            .map(|name| name.trim_start_matches('\\'))
            .chain(default_names.iter().copied())
            .partition(|name| name.contains(['*', '?']));

        NameMatcher {
            exact: exact.into_iter().map(ToString::to_string).collect(),
            globs: globs.into_iter().map(glob_to_regex).collect(),
        }
    }
}

fn glob_to_regex(glob: &str) -> Regex {
    let pattern = regex::escape(glob).replace(r"\*", ".*").replace(r"\?", ".");

    Regex::new(&format!("(?s)^{pattern}$")).expect("escaped glob is a valid regex")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(hierarchy: &Hierarchy, type_name: &str, name: &str) -> bool {
        hierarchy.is_any_of(type_name, &NameMatcher::new(&[name.to_string()], &[]))
    }

    #[test]
    fn matches_globs() {
        let hierarchy = Hierarchy::default();

        for (glob, type_name, expected) in [
            (r"App\*", r"App\Foo\Bar", true),
            (r"App\*", r"Other\Foo", false),
            (r"*Controller", r"App\HomeController", true),
            (r"*Controller", r"App\HomeService", false),
            (r"App\?oo", r"App\Foo", true),
            (r"App\?oo", r"App\Fooo", false),
            (r"Exact\Name", r"Exact\Name", true),
            ("*", r"Anything\Here", true),
        ] {
            assert_eq!(
                matches(&hierarchy, type_name, glob),
                expected,
                "{glob} on {type_name}"
            );
        }
    }

    #[test]
    fn matches_ancestors() {
        let mut hierarchy = Hierarchy::default();
        hierarchy.add("Child".into(), vec!["Middle".into()]);
        hierarchy.add("Middle".into(), vec!["Vendor\\Base".into(), "Child".into()]);

        assert!(matches(&hierarchy, "Child", "Vendor\\Base"));
        assert!(matches(&hierarchy, "Child", "\\Vendor\\Base"));
        assert!(!matches(&hierarchy, "Child", "Other"));
        assert!(!matches(&hierarchy, "Vendor\\Base", "Child"));
    }
}
