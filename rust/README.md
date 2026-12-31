# Class Leak - Rust port

A Rust port of the `class-leak check` command, built on [php-parser-in-rust](https://github.com/rectorphp/php-parser-in-rust). It is what `vendor/bin/class-leak check --blink` runs.

## Usage

`bin/class-leak-rust` builds the binary on first use, then runs it. It takes the options of the PHP command:

```bash
bin/class-leak-rust check src --skip-type="App\\Contract\\SomeInterface" --json
```

To build it ahead, run `make build` in the repository root. Tests run with `make test`.

The exit code is `1` when unused classes are found, `0` otherwise. With `--json` it is `0` in both cases, as in PHP.

## Differences from the PHP engine

- **Parent types.** PHP asks the autoloader of the project whether a class is of a skipped type. The Rust port reads parents from the scanned files. A parent outside of them, e.g. in `vendor/`, is matched by its name, but its own parents are not known.
- **Files.** A file passed directly is checked, PHP only looks into directories.
- **Attributes in JSON** are always a list. PHP prints an object when a class has the same attribute twice.

## Layout

- `src/cli.rs` - options
- `src/finder.rs` - file search and `--skip-path`
- `src/php.rs` - used names, constructor types and the declared class of one file
- `src/hierarchy.rs` - parent types and `*` patterns
- `src/filter.rs` - default skips and the search for unused classes
- `src/report.rs` - text and JSON output
- `src/runner.rs` - runs it all, files in parallel
