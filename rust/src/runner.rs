//! Reads all files in parallel, then finds the unused classes.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use crate::cli::Options;
use crate::filter::Filter;
use crate::finder::{SkippedPaths, find_php_files};
use crate::hierarchy::Hierarchy;
use crate::php::{self, PhpFile};
use crate::report::UnusedClasses;

/// Deeply nested code needs more than the default 2 MB. Only the used part takes memory.
const STACK_SIZE: usize = 64 * 1024 * 1024;

#[derive(Default)]
pub struct Usages {
    pub names: HashSet<String>,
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

    let files = read_all(&paths)?;
    for (path, file) in paths.into_iter().zip(files) {
        usages.names.extend(file.used_names);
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

    Ok(UnusedClasses::group(
        filter.unused_classes(classes, &usages, &hierarchy),
    ))
}

/// Results are in the order of the paths, whichever thread comes first.
fn read_all(paths: &[PathBuf]) -> Result<Vec<PhpFile>, String> {
    let results: Vec<OnceLock<Result<PhpFile, String>>> =
        paths.iter().map(|_| OnceLock::new()).collect();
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
                        let _ = results[index].set(php::read(path));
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
