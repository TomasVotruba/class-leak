//! Finds PHP files, sorted by their real path.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

pub fn find_php_files(paths: &[String], extensions: &[String]) -> Result<Vec<PathBuf>, String> {
    if let Some(path) = paths.iter().find(|path| !Path::new(path).exists()) {
        return Err(format!("Path \"{path}\" was not found"));
    }

    let mut files = HashSet::new();
    for path in paths {
        collect(Path::new(path), extensions, &mut files)?;
    }

    let mut files: Vec<PathBuf> = files.into_iter().collect();
    files.sort_unstable_by(|first, second| first.as_os_str().cmp(second.as_os_str()));

    Ok(files)
}

fn collect(path: &Path, extensions: &[String], files: &mut HashSet<PathBuf>) -> Result<(), String> {
    let to_message = |error| format!("Could not read \"{}\": {error}", path.display());

    if path.is_file() {
        let real_path = path.canonicalize().map_err(to_message)?;
        if is_php_file(&real_path, extensions) {
            files.insert(real_path);
        }
        return Ok(());
    }

    for entry in fs::read_dir(path).map_err(to_message)? {
        let entry = entry.map_err(to_message)?;
        // linked directories are not followed, linked files are
        if entry.file_type().map_err(to_message)?.is_dir() || entry.path().is_file() {
            collect(&entry.path(), extensions, files)?;
        }
    }

    Ok(())
}

fn is_php_file(path: &Path, extensions: &[String]) -> bool {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();

    match file_name.rsplit_once('.') {
        Some((_, extension)) if !extension.is_empty() => {
            extensions.iter().any(|allowed| allowed == extension)
        }
        _ => has_php_shebang(path),
    }
}

pub fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("Could not read file \"{}\": {error}", path.display()))
}

/// Detects executables without extension, e.g. "bin/console".
fn has_php_shebang(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };

    let mut first_line = Vec::new();
    let mut reader = BufReader::new(file).take(256);
    if reader.read_until(b'\n', &mut first_line).is_err() {
        return false;
    }

    let first_line = String::from_utf8_lossy(&first_line);
    first_line.trim().starts_with("#!") && first_line.contains("php")
}

/// Paths to skip: a bare name matches any part of the path, the rest is a real path.
pub struct SkippedPaths<'a> {
    names: Vec<&'a OsStr>,
    real_paths: Vec<PathBuf>,
}

impl<'a> SkippedPaths<'a> {
    pub fn new(paths_to_skip: &'a [String]) -> Self {
        let (real_paths, names): (Vec<&String>, Vec<&String>) = paths_to_skip
            .iter()
            .partition(|path| path.contains(['/', '\\']));

        SkippedPaths {
            names: names.into_iter().map(OsStr::new).collect(),
            real_paths: real_paths
                .into_iter()
                .filter_map(|path| Path::new(path).canonicalize().ok())
                .collect(),
        }
    }

    pub fn contains(&self, real_path: &Path) -> bool {
        real_path.iter().any(|part| self.names.contains(&part))
            || self
                .real_paths
                .iter()
                .any(|skipped| real_path.starts_with(skipped))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "tests/fixtures/finder";

    fn find(path: &str, extensions: &[&str], paths_to_skip: &[&str]) -> Vec<PathBuf> {
        let extensions: Vec<String> = extensions.iter().map(ToString::to_string).collect();
        let paths_to_skip: Vec<String> = paths_to_skip.iter().map(ToString::to_string).collect();
        let skipped_paths = SkippedPaths::new(&paths_to_skip);

        let mut files = find_php_files(&[path.to_string()], &extensions).unwrap();
        files.retain(|file| !skipped_paths.contains(file));
        files
    }

    #[test]
    fn finds_by_extension() {
        assert_eq!(find(FIXTURE, &["php", "phtml"], &[]).len(), 4);
        assert_eq!(find(FIXTURE, &["php"], &[]).len(), 3);
    }

    #[test]
    fn skips_by_directory_name() {
        assert_eq!(find(FIXTURE, &["php"], &["more-nested"]).len(), 2);
    }

    #[test]
    fn skips_by_relative_path() {
        let path_to_skip = format!("{FIXTURE}/some/more-nested");
        assert_eq!(find(FIXTURE, &["php"], &[&path_to_skip]).len(), 2);
    }

    #[test]
    fn finds_executable_by_shebang() {
        let files = find("tests/fixtures/finder-shebang", &["php"], &[]);
        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("console"));
    }

    #[test]
    fn fails_on_missing_path() {
        let error = find_php_files(&["missing".to_string()], &["php".to_string()]).unwrap_err();
        assert_eq!(error, "Path \"missing\" was not found");
    }
}
