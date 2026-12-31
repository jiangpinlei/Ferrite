//! Native entry point for the Ferrite editor.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use ferrite_app::{
    app_version, register_file_associations, run_with_options, unregister_file_associations,
    AppError, ASKPASS_ENV, ASKPASS_FILE_ENV,
};

const USAGE: &str = "Ferrite — 现代文本编辑器

用法：ferrite [选项] [文件...]

选项：
  --new-window              强制打开新窗口，不复用已有窗口
  --register-associations   写入当前用户的文件关联并退出
  --unregister-associations 清理当前用户的 Ferrite 文件关联并退出
  -h, --help                显示此帮助
  -V, --version             显示版本信息
";

fn main() -> ExitCode {
    // OpenSSH spawns this executable as its askpass helper when a password or
    // key passphrase is needed: print the secret prepared by the remote
    // backend and exit without starting the GUI.
    if std::env::var_os(ASKPASS_ENV).is_some() {
        return report_askpass_secret();
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let mut new_window = false;
    for arg in std::env::args_os().skip(1) {
        let text = arg.to_string_lossy();
        match text.as_ref() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("Ferrite {}", app_version());
                return ExitCode::SUCCESS;
            }
            "--new-window" => new_window = true,
            "--register-associations" => {
                return match register_file_associations() {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(err) => {
                        eprintln!("注册文件关联失败：{err}");
                        ExitCode::FAILURE
                    }
                };
            }
            "--unregister-associations" => {
                return match unregister_file_associations() {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(err) => {
                        eprintln!("清理文件关联失败：{err}");
                        ExitCode::FAILURE
                    }
                };
            }
            _ if text.starts_with('-') => {
                eprintln!("未知选项：{text}");
                print!("{USAGE}");
                return ExitCode::FAILURE;
            }
            _ => files.push(PathBuf::from(arg)),
        }
    }
    match run_with_options(files, new_window) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Ferrite 启动失败：{err}（{}）", err.code());
            report_launch_error(&err);
            ExitCode::FAILURE
        }
    }
}

/// Prints the secret stored for the askpass helper on stdout.
fn report_askpass_secret() -> ExitCode {
    let Some(path) = std::env::var_os(ASKPASS_FILE_ENV) else {
        return ExitCode::FAILURE;
    };
    let Ok(secret) = std::fs::read_to_string(path) else {
        return ExitCode::FAILURE;
    };
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    if out.write_all(secret.as_bytes()).is_ok() && out.flush().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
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
