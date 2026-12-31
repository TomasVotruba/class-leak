//! Prints the unused classes as text or JSON.

use std::env;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Serializer;
use serde_json::ser::PrettyFormatter;

use crate::families::Family;
use crate::php::DeclaredClass;

#[derive(Debug, Default, Serialize)]
pub struct UnusedClasses {
    unused_class_count: usize,
    pub unused_parent_less_classes: Vec<UnusedClass>,
    pub unused_classes_with_parents: Vec<UnusedClass>,
    pub unused_traits: Vec<UnusedClass>,
    /// Skipped, as likely loaded from their directory.
    pub skipped_families: Vec<Family>,
}

#[derive(Debug, Serialize)]
pub struct UnusedClass {
    file_path: PathBuf,
    pub class: String,
    attributes: Vec<String>,
}

impl UnusedClasses {
    pub fn group(classes: Vec<(PathBuf, DeclaredClass)>, skipped_families: Vec<Family>) -> Self {
        let mut result = UnusedClasses {
            unused_class_count: classes.len(),
            skipped_families,
            ..UnusedClasses::default()
        };

        for (file_path, class) in classes {
            let group = if class.has_parent {
                &mut result.unused_classes_with_parents
            } else if class.is_trait {
                &mut result.unused_traits
            } else {
                &mut result.unused_parent_less_classes
            };
            group.push(UnusedClass {
                file_path,
                class: class.name,
                attributes: class.attributes,
            });
        }

        result
    }

    fn to_json(&self) -> String {
        let mut json = Vec::new();
        let formatter = PrettyFormatter::with_indent(b"    ");
        self.serialize(&mut Serializer::with_formatter(&mut json, formatter))
            .expect("strings are always serializable");

        String::from_utf8(json).expect("JSON is UTF-8")
    }
}

/// Returns the exit code.
pub fn print(unused_classes: &UnusedClasses, is_json: bool) -> u8 {
    if is_json {
        println!("{}", unused_classes.to_json());
        return 0;
    }

    print_families(&unused_classes.skipped_families);

    if unused_classes.unused_class_count == 0 {
        println!("\n [OK] All services are used. Great job!");
        return 0;
    }

    // with and without parent are separate, as the latter can be removed more easily
    print_group(
        "Classes with a parent/interface",
        &unused_classes.unused_classes_with_parents,
    );
    print_group(
        "Classes without any parent/interface - easier to remove",
        &unused_classes.unused_parent_less_classes,
    );
    print_group(
        "Unused traits - the easiest to remove",
        &unused_classes.unused_traits,
    );

    println!(
        "\n [ERROR] Found {} unused classes.\n Remove them or skip them using \"--skip-type\" option",
        unused_classes.unused_class_count
    );
    1
}

fn print_group(title: &str, classes: &[UnusedClass]) {
    if classes.is_empty() {
        return;
    }

    let current_directory = env::current_dir().unwrap_or_default();
    println!("\n{title}:");
    for class in classes {
        println!(
            "{}",
            relative_path(&class.file_path, &current_directory).display()
        );
    }
}

fn print_families(families: &[Family]) {
    if families.is_empty() {
        return;
    }

    let current_directory = env::current_dir().unwrap_or_default();
    println!("\nSkipped, likely loaded from their directory:");
    for family in families {
        println!(
            "{} - {} classes of {}",
            relative_path(&family.directory, &current_directory).display(),
            family.class_count,
            family.parent
        );
    }
}

fn relative_path<'a>(path: &'a Path, directory: &Path) -> &'a Path {
    path.strip_prefix(directory).unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(name: &str, has_parent: bool, is_trait: bool) -> (PathBuf, DeclaredClass) {
        let class = DeclaredClass {
            name: name.to_string(),
            has_parent,
            is_trait,
            ..DeclaredClass::default()
        };
        (PathBuf::from("/project/src/Foo.php"), class)
    }

    #[test]
    fn groups_by_kind() {
        let result = UnusedClasses::group(
            vec![
                class("A", true, false),
                class("B", false, false),
                class("C", false, true),
            ],
            Vec::new(),
        );

        assert_eq!(result.unused_class_count, 3);
        assert_eq!(result.unused_classes_with_parents[0].class, "A");
        assert_eq!(result.unused_parent_less_classes[0].class, "B");
        assert_eq!(result.unused_traits[0].class, "C");
    }

    #[test]
    fn prints_json() {
        let result = UnusedClasses::group(vec![class(r"App\Foo", false, false)], Vec::new());

        assert_eq!(
            result.to_json(),
            r#"{
    "unused_class_count": 1,
    "unused_parent_less_classes": [
        {
            "file_path": "/project/src/Foo.php",
            "class": "App\\Foo",
            "attributes": []
        }
    ],
    "unused_classes_with_parents": [],
    "unused_traits": [],
    "skipped_families": []
}"#
        );
    }

    #[test]
    fn makes_path_relative() {
        let path = Path::new("/project/src/Foo.php");

        assert_eq!(
            relative_path(path, Path::new("/project")),
            Path::new("src/Foo.php")
        );
        assert_eq!(relative_path(path, Path::new("/other")), path);
    }
}
