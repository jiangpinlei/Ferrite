//! Entry point for the `ferrite-cli` binary.

use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

use ferrite_cli::run;

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    match run(&args, &mut out) {
        Ok(code) => {
            if let Err(error) = out.flush() {
                eprintln!("ferrite-cli: error[io_error]: failed to flush output: {error}");
                return ExitCode::from(1);
            }
            ExitCode::from(code)
        }
        Err(error) => {
            eprintln!("ferrite-cli: error[{}]: {error}", error.code());
            ExitCode::from(error.exit_code())
        }
    }
}
