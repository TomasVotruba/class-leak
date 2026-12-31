//! Families are many classes with the same ancestor in the same directory, nearly all of them unused.
//! These are loaded by scanning the directory, e.g. plugins or migrations.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::hierarchy::Hierarchy;
use crate::php::DeclaredClass;

const MIN_UNUSED_COUNT: usize = 10;
const MIN_UNUSED_PERCENT: usize = 80;

type Class = (PathBuf, DeclaredClass);

/// Ancestor with the directory of its descendants, and whether only direct children count.
type Key = (String, PathBuf, bool);

#[derive(Debug, Serialize)]
pub struct Family {
    pub parent: String,
    pub directory: PathBuf,
    pub class_count: usize,
}

/// Number of classes in each possible family.
pub fn sizes(classes: &[Class], hierarchy: &Hierarchy) -> HashMap<Key, usize> {
    let mut sizes = HashMap::new();
    for key in classes.iter().flat_map(|class| keys(class, hierarchy)) {
        *sizes.entry(key).or_default() += 1;
    }

    sizes
}

/// Moves families out of the unused classes, the biggest first.
pub fn extract(
    unused_classes: &mut Vec<Class>,
    sizes: &HashMap<Key, usize>,
    hierarchy: &Hierarchy,
) -> Vec<Family> {
    let mut families: Vec<(Key, usize)> = self::sizes(unused_classes, hierarchy)
        .into_iter()
        .filter(|(key, unused_count)| {
            *unused_count >= MIN_UNUSED_COUNT
                && unused_count * 100 >= sizes[key] * MIN_UNUSED_PERCENT
        })
        .collect();
    families.sort_unstable_by(|(first, first_count), (second, second_count)| {
        (second_count, first).cmp(&(first_count, second))
    });

    families
        .into_iter()
        .filter_map(|(key, _)| {
            let count_before = unused_classes.len();
            unused_classes.retain(|class| !keys(class, hierarchy).contains(&key));

            // a class with more parents is counted only once
            let class_count = count_before - unused_classes.len();
            let (parent, directory, _) = key;
            (class_count > 0).then_some(Family {
                parent,
                directory,
                class_count,
            })
        })
        .collect()
}

/// Exceptions are thrown by name, so an unused one is never loaded otherwise.
fn keys((path, class): &Class, hierarchy: &Hierarchy) -> Vec<Key> {
    let directory = path.parent().unwrap_or(Path::new(""));
    let ancestors = ancestors(&class.name, hierarchy);
    if ancestors.iter().any(|name| name.ends_with("Exception")) {
        return Vec::new();
    }

    let direct_parents = hierarchy.parents(&class.name).iter().cloned();
    direct_parents
        .map(|parent| (parent, directory.to_path_buf(), true))
        .chain(
            ancestors
                .into_iter()
                .map(|ancestor| (ancestor, directory.to_path_buf(), false)),
        )
        .collect()
}

/// Parents, their parents etc., each once.
fn ancestors(class_name: &str, hierarchy: &Hierarchy) -> Vec<String> {
    let mut ancestors: Vec<String> = Vec::new();
    let mut names = vec![class_name.to_string()];
    while let Some(name) = names.pop() {
        for parent in hierarchy.parents(&name) {
            if !ancestors.contains(parent) && parent != class_name {
                ancestors.push(parent.clone());
                names.push(parent.clone());
            }
        }
    }

    ancestors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classes(parent: &str, count: usize, hierarchy: &mut Hierarchy) -> Vec<Class> {
        (0..count)
            .map(|index| {
                let name = format!("{parent}{index}");
                hierarchy.add(name.clone(), vec![parent.to_string()]);
                let class = DeclaredClass {
                    name,
                    ..DeclaredClass::default()
                };
                (PathBuf::from("/src/Some.php"), class)
            })
            .collect()
    }

    fn extract_from(parent: &str, all_count: usize, unused_count: usize) -> (usize, Vec<Family>) {
        let mut hierarchy = Hierarchy::default();
        let mut classes = classes(parent, all_count, &mut hierarchy);
        let sizes = sizes(&classes, &hierarchy);
        classes.truncate(unused_count);

        let families = extract(&mut classes, &sizes, &hierarchy);
        (classes.len(), families)
    }

    #[test]
    fn extracts_mostly_unused_family() {
        let (left_count, families) = extract_from("Plugin", 12, 10);

        assert_eq!(left_count, 0);
        assert_eq!(families.len(), 1);
        assert_eq!(families[0].parent, "Plugin");
        assert_eq!(families[0].directory, Path::new("/src"));
        assert_eq!(families[0].class_count, 10);
    }

    #[test]
    fn extracts_children_of_other_members() {
        let mut hierarchy = Hierarchy::default();
        let mut classes = classes("Plugin", 10, &mut hierarchy);
        classes.extend(self::classes("Plugin0", 2, &mut hierarchy));
        let sizes = sizes(&classes, &hierarchy);

        let families = extract(&mut classes, &sizes, &hierarchy);

        assert!(classes.is_empty());
        assert_eq!(families.len(), 1);
        assert_eq!(families[0].class_count, 12);
    }

    #[test]
    fn extracts_unused_children_with_used_grandchildren() {
        let mut hierarchy = Hierarchy::default();
        let mut classes = classes("Plugin", 10, &mut hierarchy);
        let used_classes = self::classes("Plugin0", 9, &mut hierarchy);
        let sizes = sizes(&[classes.clone(), used_classes].concat(), &hierarchy);

        let families = extract(&mut classes, &sizes, &hierarchy);

        assert!(classes.is_empty());
        assert_eq!(families[0].class_count, 10);
    }

    #[test]
    fn keeps_small_mostly_used_and_exception_ones() {
        for (parent, all_count, unused_count) in [
            ("Plugin", 9, 9),
            ("Plugin", 20, 10),
            ("AppException", 12, 12),
        ] {
            let (left_count, families) = extract_from(parent, all_count, unused_count);

            assert_eq!(left_count, unused_count);
            assert!(families.is_empty());
        }
    }
}
