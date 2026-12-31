use std::process::ExitCode;

use class_leak::{cli, report, runner};

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();

    let options = match cli::parse(&arguments) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("Error: {message}\n\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };

    match runner::run(&options) {
        Ok(result) => ExitCode::from(report::print(&result, options.json)),
        Err(message) => {
            eprintln!("Error: {message}");
            ExitCode::FAILURE
        }
    }
}
