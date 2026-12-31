//! Command line of `check`, options and paths in any order.

pub const USAGE: &str = "Usage: class-leak check <paths...> [options]

  --skip-type <type>            class type to skip (repeatable)
  --skip-suffix <suffix>        class suffix to skip (repeatable)
  --skip-path <path>            path or directory name to skip (repeatable)
  --skip-attribute <attribute>  class attribute to skip (repeatable)
  --file-extension <extension>  file extension to check (repeatable, default php)
  --include-entities            include Doctrine ORM and ODM entities
  --json                        output as JSON";

#[derive(Debug, Default)]
pub struct Options {
    pub paths: Vec<String>,
    pub skip_types: Vec<String>,
    pub skip_suffixes: Vec<String>,
    pub skip_paths: Vec<String>,
    pub skip_attributes: Vec<String>,
    pub file_extensions: Vec<String>,
    pub include_entities: bool,
    pub json: bool,
}

pub fn parse(arguments: &[String]) -> Result<Options, String> {
    let mut arguments = arguments.iter();
    if arguments.next().map(String::as_str) != Some("check") {
        return Err("only the \"check\" command is available".to_string());
    }

    let mut options = Options::default();
    while let Some(argument) = arguments.next() {
        if !argument.starts_with("--") {
            options.paths.push(argument.clone());
            continue;
        }

        match argument.as_str() {
            "--include-entities" => {
                options.include_entities = true;
                continue;
            }
            "--json" => {
                options.json = true;
                continue;
            }
            // kept for backward compatibility
            "--ansi" | "--blink" => continue,
            _ => {}
        }

        let (name, inline_value) = match argument.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (argument.as_str(), None),
        };
        let values = match name {
            "--skip-type" => &mut options.skip_types,
            "--skip-suffix" => &mut options.skip_suffixes,
            "--skip-path" => &mut options.skip_paths,
            "--skip-attribute" => &mut options.skip_attributes,
            "--file-extension" => &mut options.file_extensions,
            _ => return Err(format!("unknown option \"{argument}\"")),
        };
        let value = inline_value
            .or_else(|| arguments.next().cloned())
            .ok_or_else(|| format!("option \"{name}\" needs a value"))?;
        values.push(value);
    }

    if options.paths.is_empty() {
        return Err("no paths given".to_string());
    }
    if options.file_extensions.is_empty() {
        options.file_extensions.push("php".to_string());
    }

    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(arguments: &[&str]) -> Result<Options, String> {
        let arguments: Vec<String> = arguments.iter().map(ToString::to_string).collect();
        parse(&arguments)
    }

    #[test]
    fn options_and_paths_in_any_order() {
        let options = parse_all(&[
            "check",
            "--skip-type",
            "App\\First",
            "src",
            "--skip-type=App\\Second",
            "--json",
            "packages",
        ])
        .unwrap();

        assert_eq!(options.paths, ["src", "packages"]);
        assert_eq!(options.skip_types, ["App\\First", "App\\Second"]);
        assert_eq!(options.file_extensions, ["php"]);
        assert!(options.json);
        assert!(!options.include_entities);
    }

    #[test]
    fn invalid_arguments() {
        assert!(parse_all(&[]).is_err());
        assert!(parse_all(&["check"]).is_err());
        assert!(parse_all(&["check", "src", "--unknown"]).is_err());
        assert!(parse_all(&["check", "src", "--skip-type"]).is_err());
    }
}
