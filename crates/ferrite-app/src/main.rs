//! Native entry point for the Ferrite editor.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

use ferrite_app::{run, AppError};

const USAGE: &str = "Ferrite — 现代文本编辑器

用法：ferrite [选项] [文件...]

选项：
  -h, --help       显示此帮助
  -V, --version    显示版本信息
";

fn main() -> ExitCode {
    let mut files: Vec<PathBuf> = Vec::new();
    for arg in std::env::args_os().skip(1) {
        let text = arg.to_string_lossy();
        match text.as_ref() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("Ferrite {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ if text.starts_with('-') => {
                eprintln!("未知选项：{text}");
                print!("{USAGE}");
                return ExitCode::FAILURE;
            }
            _ => files.push(PathBuf::from(arg)),
        }
    }
    match run(files) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Ferrite 启动失败：{err}（{}）", err.code());
            report_launch_error(&err);
            ExitCode::FAILURE
        }
    }
}

/// Shows a native dialog for launch failures in GUI builds where stderr is
/// not attached to a console.
fn report_launch_error(err: &AppError) {
    let message = format!("{err}\n\n错误码：{}", err.code());
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Ferrite")
        .set_description(message)
        .show();
}
