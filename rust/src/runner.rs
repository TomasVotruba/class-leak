//! Reads all files in parallel, then finds the unused classes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use crate::cli::Options;
use crate::families;
use crate::filter::Filter;
use crate::finder::{SkippedPaths, find_php_files};
use crate::hierarchy::Hierarchy;
use crate::magento;
use crate::mentions;
use crate::php::{self, DeclaredClass};
use crate::report::UnusedClasses;

/// Deeply nested code needs more than the default 2 MB. Only the used part takes memory.
const STACK_SIZE: usize = 64 * 1024 * 1024;

#[derive(Default)]
pub struct Usages {
    pub names: HashSet<String>,
    pub string_names: HashSet<String>,
    /// Patterns of names put together at runtime.
    pub dynamic_names: HashSet<String>,
    pub vague_names: HashSet<String>,
    pub words: HashSet<String>,
    /// Types with all their children registered as services.
    pub autoconfigured_types: Vec<String>,
    pub injected_names: HashSet<String>,
}

pub fn run(options: &Options) -> Result<UnusedClasses, String> {
    let filter = Filter::new(
        &options.skip_types,
        &options.skip_suffixes,
        &options.skip_attributes,
        options.include_entities,
    )?;

    // look for usage in every path, but check only classes that are not in the skipped ones
    let paths = find_php_files(&options.paths, &options.file_extensions)?;
    let skipped_paths = SkippedPaths::new(&options.skip_paths);

    let mut usages = Usages::default();
    let mut hierarchy = Hierarchy::default();
    let mut classes = Vec::new();

    let files = read_all(&paths, php::read)?;
    for (path, file) in paths.iter().cloned().zip(files) {
        usages.names.extend(file.used_names);
        usages.string_names.extend(file.string_names);
        usages.dynamic_names.extend(file.dynamic_names);
        usages.vague_names.extend(file.vague_names);
        usages.words.extend(file.words);
        usages
            .autoconfigured_types
            .extend(file.autoconfigured_types);
        usages.injected_names.extend(file.injected_names);
        for (class_name, parent_names) in file.hierarchy {
            hierarchy.add(class_name, parent_names);
        }

        if let Some(class) = file.class
            && !skipped_paths.contains(&path)
        {
            classes.push((path, class));
        }
    }

    let family_sizes = families::sizes(&classes, &hierarchy);
    let mut unused_classes = filter.unused_classes(classes, &usages, &hierarchy);
    remove_mentioned(&mut unused_classes, &options.paths, &paths)?;

    let families = families::extract(&mut unused_classes, &family_sizes, &hierarchy);

    Ok(UnusedClasses::group(unused_classes, families))
}

/// Removes classes named in a config or template, or called by a Magento alias.
fn remove_mentioned(
    unused_classes: &mut Vec<(PathBuf, DeclaredClass)>,
    paths: &[String],
    php_files: &[PathBuf],
) -> Result<(), String> {
    // a single word is too vague to be a class name
    let class_names: HashSet<String> = unused_classes
        .iter()
        .map(|(_, class)| class.name.clone())
        .filter(|name| name.contains(['\\', '_']))
        .collect();
    if class_names.is_empty() {
        return Ok(());
    }

    let mut files = find_php_files(paths, &mentions::EXTENSIONS.map(ToString::to_string))?;
    files.retain(|file| mentions::is_source(file));
    // inline HTML of a template is not parsed
    files.extend(
        php_files
            .iter()
            .filter(|file| mentions::is_blade(file))
            .cloned(),
    );

    let mut mentioned_names: HashSet<String> =
        read_all(&files, |file| mentions::read(file, &class_names))?
            .into_iter()
            .flatten()
            .collect();

    let mut prefixes: HashMap<String, HashSet<String>> = HashMap::new();
    for (prefix, group) in read_all(&files, magento::read_prefixes)?
        .into_iter()
        .flatten()
    {
        prefixes.entry(prefix).or_default().insert(group);
    }
    let aliases = magento::aliases(&class_names, &prefixes);
    if !aliases.is_empty() {
        files.extend_from_slice(php_files);
        let called_names = read_all(&files, |file| magento::read(file, &aliases))?;
        mentioned_names.extend(called_names.into_iter().flatten());
    }

    unused_classes.retain(|(_, class)| !mentioned_names.contains(&class.name));

    Ok(())
}

/// Results are in the order of the paths, whichever thread comes first.
fn read_all<T: Send + Sync>(
    paths: &[PathBuf],
    read: impl Fn(&Path) -> Result<T, String> + Sync,
) -> Result<Vec<T>, String> {
    let results: Vec<OnceLock<Result<T, String>>> = paths.iter().map(|_| OnceLock::new()).collect();
    let next_index = AtomicUsize::new(0);
    let worker_count = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(paths.len());

    thread::scope(|scope| {
        for _ in 0..worker_count {
            thread::Builder::new()
                .stack_size(STACK_SIZE)
                .spawn_scoped(scope, || {
                    loop {
                        let index = next_index.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(index) else { break };
                        let _ = results[index].set(read(path));
                    }
                })
                .map_err(|error| format!("Could not start a thread: {error}"))?;
        }
        Ok::<(), String>(())
    })?;

    results
        .into_iter()
        .map(|result| result.into_inner().expect("every path was read"))
        .collect()
}
