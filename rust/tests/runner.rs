use class_leak::cli::Options;
use class_leak::report::{UnusedClass, UnusedClasses};
use class_leak::runner;

fn run(options: Options) -> UnusedClasses {
    run_on("runner", options)
}

fn run_on(fixture: &str, options: Options) -> UnusedClasses {
    runner::run(&Options {
        paths: vec![format!("tests/fixtures/{fixture}")],
        file_extensions: vec!["php".to_string()],
        ..options
    })
    .unwrap()
}

fn names(classes: &[UnusedClass]) -> Vec<&str> {
    classes.iter().map(|class| class.class.as_str()).collect()
}

#[test]
fn groups_unused_classes() {
    let result = run(Options::default());

    // UsedService is injected to Consumer, OrphanClass is a parent of OrphanWithParent
    assert_eq!(
        names(&result.unused_parent_less_classes),
        ["Demo\\Consumer"]
    );
    assert_eq!(
        names(&result.unused_classes_with_parents),
        ["Demo\\OrphanWithParent"]
    );
    assert_eq!(names(&result.unused_traits), ["Demo\\OrphanTrait"]);
}

#[test]
fn skips_by_type_suffix_and_path() {
    let by_type = run(Options {
        skip_types: vec!["Demo\\OrphanClass".to_string()],
        ..Options::default()
    });
    assert!(by_type.unused_classes_with_parents.is_empty());

    let by_suffix = run(Options {
        skip_suffixes: vec!["Trait".to_string()],
        ..Options::default()
    });
    assert!(by_suffix.unused_traits.is_empty());

    // a skipped file still uses other classes
    let by_path = run(Options {
        skip_paths: vec!["Consumer.php".to_string()],
        ..Options::default()
    });
    assert!(by_path.unused_parent_less_classes.is_empty());
}

#[test]
fn skips_class_with_own_listener_attribute_only() {
    for fixture in ["ClassLevelListener", "MethodLevelListener"] {
        let result = run_on(&format!("listeners/{fixture}"), Options::default());
        assert!(result.unused_parent_less_classes.is_empty(), "{fixture}");
    }

    // the attribute is on the parent, not on this class
    let result = run_on("listeners/InheritedListener", Options::default());
    assert_eq!(result.unused_classes_with_parents.len(), 1);
}

#[test]
fn fails_on_short_attribute_name() {
    let options = Options {
        skip_attributes: vec!["AsController".to_string()],
        ..Options::default()
    };
    assert!(
        runner::run(&options)
            .unwrap_err()
            .contains("is a short name")
    );
}

#[test]
fn skips_classes_named_in_strings_configs_and_templates() {
    let result = run_on("indirect", Options::default());
    assert_eq!(names(&result.unused_parent_less_classes), ["Demo\\Unused"]);

    // only the given paths are searched
    let result = run_on("indirect/src", Options::default());
    assert_eq!(
        names(&result.unused_parent_less_classes),
        ["Demo\\InConfig", "Demo\\InTemplate", "Demo\\Unused"]
    );
}
