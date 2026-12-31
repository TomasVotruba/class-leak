# Class Leak in Rust

Built on [php-parser-in-rust](https://github.com/rectorphp/php-parser-in-rust). `bin/class-leak` builds the binary on first use, then runs it. To build it ahead, run `make build` in the repository root. Tests run with `make test`.

The exit code is `1` when unused classes are found, `0` otherwise. With `--json` it is `0` in both cases.

Parent types are read from the scanned files. A parent outside of them, e.g. in `vendor/`, is matched by its name, but its own parents are not known.

## Layout

- `src/cli.rs` - options
- `src/finder.rs` - file search and `--skip-path`
- `src/php.rs` - used names, constructor types and the declared class of one file
- `src/hierarchy.rs` - parent types and `*` patterns
- `src/filter.rs` - default skips and the search for unused classes
- `src/mentions.rs` - class names in configs and templates
- `src/magento.rs` - Magento 1 class aliases
- `src/families.rs` - classes likely loaded from their directory
- `src/report.rs` - text and JSON output
- `src/runner.rs` - runs it all, files in parallel
