# Class Leak

[![Downloads total](https://img.shields.io/packagist/dt/tomasvotruba/class-leak.svg?style=flat-square)](https://packagist.org/packages/tomasvotruba/class-leak/stats)

Find leaking classes that you never use... and get rid of them.

## Install

```bash
composer require tomasvotruba/class-leak --dev
```

The tool is written in Rust and does not run your code. The first run builds the binary, so a [Rust toolchain](https://rustup.rs) is required, on Linux or macOS.

## Usage

Pass directories you want to check:

```bash
vendor/bin/class-leak check src
```

Make sure to exclude `/tests` directories, to keep reporting classes that are used in tests, but never used in the code-base.

<br>

Many types are excluded by default, as they're collected by framework magic, e.g. console command classes.

<br>

Class names in strings count as used too, even those put together at runtime, e.g. `'App\\Transport\\' . $type` or `sprintf('App\\Transport\\%s', $type)`. Do you use classes in configs or templates? Add their directories, so XML, YAML, NEON, JSON, Twig, Latte, PHTML and TPL files are searched as well:

```bash
vendor/bin/class-leak check src config templates
```

<br>

Children of a type registered with `registerForAutoconfiguration()` or `#[AutoconfigureTag]` count as used. So do families - 10 or more classes with the same parent or ancestor in the same directory, with at least 80 % of them unused. These are mostly plugins loaded from their directory, so they are listed separately and do not count as an error.

<br>

## Exclude what you use

Do you want to skip classes of certain type?

```bash
vendor/bin/class-leak check src --skip-type="App\\Contract\\SomeInterface"
```

<br>

Classes ending with `Controller`, `Test` or `TestCase` are skipped by default, as they are called by the router or the test runner. What if your other classes do no implement any type?

```bash
vendor/bin/class-leak check src --skip-suffix="Handler"
```

<br>

Do you want to skip classes using a specific attribute?

```bash
vendor/bin/class-leak check src --skip-attribute="App\\Attribute\\AsController"
```

<br>

Happy coding!
