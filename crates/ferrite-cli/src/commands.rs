//! Implementations of the `ferrite-cli` subcommands.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use ferrite_config::{config_path, AppConfig};
use ferrite_core::{find_all, Document};
use serde::Serialize;

use crate::args::{Command, ConfigAction, ConvertArgs, SearchArgs};
use crate::bench;
use crate::error::{CliError, EXIT_NO_MATCHES, EXIT_OK};

/// Maximum number of characters of a line shown in text search output.
const SEARCH_LINE_PREVIEW_CHARS: usize = 240;

/// Runs a parsed command and returns its process exit code.
pub(crate) fn execute<W: Write>(command: Command, out: &mut W) -> Result<u8, CliError> {
    match command {
        Command::Info { files, json } => cmd_info(&files, json, out),
        Command::Stats { file, json } => cmd_stats(&file, json, out),
        Command::Search(search) => cmd_search(&search, out),
        Command::Convert(convert) => cmd_convert(&convert, out),
        Command::Bench(bench_args) => bench::cmd_bench(&bench_args, out),
        Command::Config(action) => cmd_config(action, out),
    }
}

#[derive(Debug, Serialize)]
struct InfoRecord {
    path: String,
    file_bytes: u64,
    document_bytes: usize,
    lines: usize,
    encoding: &'static str,
    line_ending: &'static str,
    had_decode_errors: bool,
    memory_mapped: bool,
    pieces: usize,
}

fn info_record(path: &Path) -> Result<InfoRecord, CliError> {
    let document = Document::open(path)?;
    let file_bytes = fs::metadata(path)?.len();
    Ok(InfoRecord {
        path: path.display().to_string(),
        file_bytes,
        document_bytes: document.len(),
        lines: document.line_count(),
        encoding: document.encoding().label(),
        line_ending: document.line_ending().label(),
        had_decode_errors: document.decode_had_errors(),
        memory_mapped: document.is_pristine_mapped(),
        pieces: document.piece_count(),
    })
}

fn cmd_info<W: Write>(files: &[PathBuf], json: bool, out: &mut W) -> Result<u8, CliError> {
    let mut records = Vec::with_capacity(files.len());
    for path in files {
        records.push(info_record(path)?);
    }
    if json {
        let rendered = if records.len() == 1 {
            serde_json::to_string_pretty(&records[0])?
        } else {
            serde_json::to_string_pretty(&records)?
        };
        writeln!(out, "{rendered}")?;
    } else {
        for record in &records {
            writeln!(out, "{}", record.path)?;
            writeln!(out, "  file bytes: {}", record.file_bytes)?;
            writeln!(out, "  document bytes: {}", record.document_bytes)?;
            writeln!(out, "  lines: {}", record.lines)?;
            writeln!(out, "  encoding: {}", record.encoding)?;
            writeln!(out, "  line ending: {}", record.line_ending)?;
            writeln!(out, "  memory mapped: {}", yes_no(record.memory_mapped))?;
            writeln!(out, "  pieces: {}", record.pieces)?;
            writeln!(out, "  decode errors: {}", yes_no(record.had_decode_errors))?;
        }
    }
    Ok(EXIT_OK)
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

#[derive(Debug, Serialize)]
struct StatsRecord {
    path: String,
    bytes: usize,
    lines: usize,
    chars: usize,
    words: usize,
}

fn cmd_stats<W: Write>(file: &Path, json: bool, out: &mut W) -> Result<u8, CliError> {
    let document = Document::open(file)?;
    let stats = document.stats();
    let record = StatsRecord {
        path: file.display().to_string(),
        bytes: stats.bytes,
        lines: stats.lines,
        chars: stats.chars,
        words: stats.words,
    };
    if json {
        let rendered = serde_json::to_string_pretty(&record)?;
        writeln!(out, "{rendered}")?;
    } else {
        writeln!(out, "{}", record.path)?;
        writeln!(out, "  bytes: {}", record.bytes)?;
        writeln!(out, "  lines: {}", record.lines)?;
        writeln!(out, "  chars: {}", record.chars)?;
        writeln!(out, "  words: {}", record.words)?;
    }
    Ok(EXIT_OK)
}

#[derive(Debug, Serialize)]
struct MatchRecord {
    path: String,
    line: usize,
    column: usize,
    start: usize,
    end: usize,
    matched: String,
    text: String,
}

fn cmd_search<W: Write>(args: &SearchArgs, out: &mut W) -> Result<u8, CliError> {
    let mut total_matches = 0usize;
    for file in &args.files {
        let document = Document::open(file)?;
        let mut matches = find_all(&document, &args.query, &args.options)?;
        if let Some(limit) = args.max_count {
            matches.truncate(limit);
        }
        total_matches += matches.len();

        if args.count_only {
            writeln!(out, "{}:{}", file.display(), matches.len())?;
            continue;
        }
        if args.files_with_matches {
            if !matches.is_empty() {
                writeln!(out, "{}", file.display())?;
            }
            continue;
        }

        for found in &matches {
            let (line_index, column) = document.line_col(found.start)?;
            let text = document.read_line_text(line_index)?;
            if args.json {
                let matched = match document.slice(found.range()) {
                    Ok(bytes) => String::from_utf8_lossy(bytes.as_ref()).into_owned(),
                    Err(_) => String::new(),
                };
                let record = MatchRecord {
                    path: file.display().to_string(),
                    line: line_index + 1,
                    column: column + 1,
                    start: found.start,
                    end: found.end,
                    matched,
                    text,
                };
                writeln!(out, "{}", serde_json::to_string(&record)?)?;
            } else {
                writeln!(
                    out,
                    "{}:{}:{}: {}",
                    file.display(),
                    line_index + 1,
                    column + 1,
                    clip_line(&text, SEARCH_LINE_PREVIEW_CHARS)
                )?;
            }
        }
    }
    if total_matches == 0 {
        Ok(EXIT_NO_MATCHES)
    } else {
        Ok(EXIT_OK)
    }
}

/// Shortens a line to at most `max_chars` characters, appending `…` when cut.
fn clip_line(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut clipped = String::with_capacity(max_chars.saturating_mul(4).saturating_add(3));
    for (index, ch) in text.chars().enumerate() {
        if index >= max_chars {
            clipped.push('…');
            break;
        }
        clipped.push(ch);
    }
    clipped
}

/// Rewrites every line terminator in `text` to `ending`.
fn rewrite_line_endings(text: &str, ending: ferrite_core::LineEnding) -> String {
    let terminator = ending.as_str();
    let mut rewritten = String::with_capacity(text.len() + text.len() / 16);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                rewritten.push_str(terminator);
            }
            '\n' => rewritten.push_str(terminator),
            other => rewritten.push(other),
        }
    }
    rewritten
}

fn cmd_convert<W: Write>(args: &ConvertArgs, out: &mut W) -> Result<u8, CliError> {
    let document = Document::open(&args.input)?;
    let source_encoding = document.encoding();
    let source_ending = document.line_ending();
    let source_lines = document.line_count();
    let had_errors = document.decode_had_errors();
    let text = document.text()?;
    let target_encoding = args.encoding.unwrap_or(source_encoding);
    let target_ending = args.line_ending.unwrap_or(source_ending);
    let text = if args.line_ending.is_some() {
        rewrite_line_endings(&text, target_ending)
    } else {
        text
    };

    let mut converted = Document::from_text(&text);
    converted.set_encoding(target_encoding);
    converted.set_line_ending(target_ending);
    converted.save_as(&args.output)?;

    if !args.quiet {
        writeln!(
            out,
            "converted {} -> {}: encoding {} -> {}, line endings {} -> {}, {source_lines} lines",
            args.input.display(),
            args.output.display(),
            source_encoding.label(),
            target_encoding.label(),
            source_ending.label(),
            target_ending.label()
        )?;
    }
    if had_errors {
        writeln!(
            out,
            "warning: malformed byte sequences in the source were replaced with U+FFFD"
        )?;
    }
    Ok(EXIT_OK)
}

fn cmd_config<W: Write>(action: ConfigAction, out: &mut W) -> Result<u8, CliError> {
    let path = config_path();
    match action {
        ConfigAction::Path => {
            writeln!(out, "{}", path.display())?;
        }
        ConfigAction::Show => {
            let (config, error) = AppConfig::load_or_default(&path);
            if let Some(error) = error {
                return Err(error.into());
            }
            let rendered = serde_json::to_string_pretty(&config)?;
            writeln!(out, "{rendered}")?;
        }
    }
    Ok(EXIT_OK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{parse, Invocation};
    use crate::error::EXIT_USAGE;
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "ferrite-cli-test-{}-{label}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn file(&self, name: &str, bytes: &[u8]) -> String {
            let path = self.path.join(name);
            fs::write(&path, bytes).expect("write fixture");
            path.to_string_lossy().into_owned()
        }

        fn path(&self, name: &str) -> String {
            self.path.join(name).to_string_lossy().into_owned()
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn run_cli(args: &[&str]) -> Result<(u8, String), CliError> {
        let os_args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let mut out = Vec::new();
        let code = crate::run(&os_args, &mut out)?;
        Ok((code, String::from_utf8(out).expect("utf-8 output")))
    }

    #[test]
    fn help_and_version_succeed() {
        let (code, text) = run_cli(&["--help"]).expect("help");
        assert_eq!(code, 0);
        assert!(text.contains("USAGE"));
        let (code, text) = run_cli(&["--version"]).expect("version");
        assert_eq!(code, 0);
        assert!(text.starts_with("ferrite-cli "));
    }

    #[test]
    fn usage_errors_map_to_exit_code_two() {
        let error = run_cli(&["info"]).expect_err("missing file must fail");
        assert_eq!(error.code(), "missing_argument");
        assert_eq!(error.exit_code(), EXIT_USAGE);
        let error = run_cli(&["search", "--bogus", "q", "f"]).expect_err("unknown option");
        assert_eq!(error.code(), "unknown_option");
        assert_eq!(error.exit_code(), EXIT_USAGE);
    }

    #[test]
    fn info_reports_encoding_and_line_endings_as_json() {
        let dir = TestDir::new("info");
        let file = dir.file("crlf.txt", b"hello\r\nworld\r\n");
        let (code, text) = run_cli(&["info", "--json", &file]).expect("info");
        assert_eq!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["file_bytes"], 14);
        assert_eq!(value["document_bytes"], 14);
        assert_eq!(value["lines"], 3);
        assert_eq!(value["encoding"], "UTF-8");
        assert_eq!(value["line_ending"], "CRLF");
        assert_eq!(value["memory_mapped"], true);
        assert_eq!(value["had_decode_errors"], false);

        let (_, human) = run_cli(&["info", &file]).expect("info text");
        assert!(human.contains("encoding: UTF-8"));
        assert!(human.contains("line ending: CRLF"));
    }

    #[test]
    fn info_json_uses_an_array_for_multiple_files() {
        let dir = TestDir::new("info-many");
        let first = dir.file("a.txt", b"alpha");
        let second = dir.file("b.txt", b"beta");
        let (code, text) = run_cli(&["info", "--json", &first, &second]).expect("info");
        assert_eq!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        let records = value.as_array().expect("array");
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["file_bytes"], 5);
    }

    #[test]
    fn stats_counts_bytes_chars_words_and_lines() {
        let dir = TestDir::new("stats");
        let file = dir.file("sample.txt", "alpha beta\ngamma 中文\n".as_bytes());
        let (code, text) = run_cli(&["stats", "--json", &file]).expect("stats");
        assert_eq!(code, 0);
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["bytes"], 24);
        assert_eq!(value["lines"], 3);
        assert_eq!(value["chars"], 20);
        assert_eq!(value["words"], 4);
    }

    #[test]
    fn search_prints_text_and_json_matches() {
        let dir = TestDir::new("search");
        let file = dir.file(
            "code.rs",
            b"fn main() {\n    let needle = 1;\n}\nneedle needle\n",
        );

        let (code, text) = run_cli(&["search", "-s", "needle", &file]).expect("search");
        assert_eq!(code, 0);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(
            lines[0].ends_with(":2:9:     let needle = 1;"),
            "{:?}",
            lines[0]
        );
        assert!(lines[2].ends_with(":4:8: needle needle"), "{:?}", lines[2]);

        let (code, text) = run_cli(&["search", "-s", "--json", "needle", &file]).expect("search");
        assert_eq!(code, 0);
        let records: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).expect("json line"))
            .collect();
        assert_eq!(records.len(), 3);
        assert_eq!(records[0]["line"], 2);
        assert_eq!(records[0]["column"], 9);
        assert_eq!(records[0]["matched"], "needle");
        assert_eq!(records[0]["text"], "    let needle = 1;");
        assert_eq!(records[2]["column"], 8);

        // Default search is case-insensitive.
        let (code, text) = run_cli(&["search", "NEEDLE", &file]).expect("search");
        assert_eq!(code, 0);
        assert_eq!(text.lines().count(), 3);

        let (code, text) = run_cli(&["search", "missing", &file]).expect("search none");
        assert_eq!(code, 1);
        assert!(text.is_empty());
    }

    #[test]
    fn search_supports_count_limit_word_and_regex() {
        let dir = TestDir::new("search-modes");
        let file = dir.file("words.txt", b"cat scatter cat\nCAT catalog\n");

        let (code, text) =
            run_cli(&["search", "-w", "-s", "--count", "cat", &file]).expect("whole word");
        assert_eq!(code, 0);
        // Case-sensitive whole word: two standalone "cat" on line 1.
        assert_eq!(text.trim(), format!("{file}:2"));

        let (code, text) = run_cli(&["search", "-w", "--count", "cat", &file]).expect("word");
        assert_eq!(code, 0);
        // Case-insensitive whole word also matches "CAT" but not "scatter"/"catalog".
        assert_eq!(text.trim(), format!("{file}:3"));

        let (code, text) = run_cli(&["search", "--count", "cat", &file]).expect("count");
        assert_eq!(code, 0);
        // Case-insensitive substrings: "cat", scatter's "cat", "cat" (3) + "CAT",
        // catalog's "cat" (2) = 5 total.
        assert_eq!(text.trim(), format!("{file}:5"));

        let (code, text) =
            run_cli(&["search", "-m", "2", "--count", "cat", &file]).expect("limited");
        assert_eq!(code, 0);
        assert_eq!(text.trim(), format!("{file}:2"));

        let (code, text) = run_cli(&["search", "-l", "cat", &file]).expect("files with matches");
        assert_eq!(code, 0);
        assert_eq!(text.trim(), file);

        let (code, text) = run_cli(&["search", "-E", "-s", "c[a-z]+t", &file]).expect("regex");
        assert_eq!(code, 0);
        // Line 1: "cat", "scatter" -> "cat", "cat" (3); line 2: "catalog" -> "cat" (1).
        assert_eq!(text.lines().count(), 4);

        let error = run_cli(&["search", "-E", "(", &file]).expect_err("bad regex");
        assert_eq!(error.code(), "invalid_pattern");
        assert_eq!(error.exit_code(), 1);
    }

    #[test]
    fn convert_rewrites_encoding_and_line_endings() {
        let dir = TestDir::new("convert");
        let input = dir.file("input.txt", b"a\nb\n");
        let output = dir.path("output.txt");

        let (code, summary) = run_cli(&[
            "convert",
            "--encoding",
            "utf-8-bom",
            "--line-ending",
            "crlf",
            &input,
            &output,
        ])
        .expect("convert");
        assert_eq!(code, 0);
        assert!(summary.contains("UTF-8 BOM"), "{summary}");
        assert!(summary.contains("CRLF"), "{summary}");
        let bytes = fs::read(&output).expect("read output");
        assert_eq!(bytes, b"\xEF\xBB\xBFa\r\nb\r\n");

        let (code, info) = run_cli(&["info", &output]).expect("info output");
        assert_eq!(code, 0);
        assert!(info.contains("encoding: UTF-8 BOM"));
        assert!(info.contains("line ending: CRLF"));

        let back = dir.path("back.txt");
        let (code, summary) = run_cli(&[
            "convert",
            "--encoding",
            "utf-8",
            "--line-ending",
            "lf",
            "--quiet",
            &output,
            &back,
        ])
        .expect("convert back");
        assert_eq!(code, 0);
        assert!(summary.is_empty());
        assert_eq!(fs::read(&back).expect("read back"), b"a\nb\n");

        let utf16 = dir.path("utf16.txt");
        let (code, _) =
            run_cli(&["convert", "--encoding", "utf-16le", &input, &utf16]).expect("utf16");
        assert_eq!(code, 0);
        let bytes = fs::read(&utf16).expect("read utf16");
        assert_eq!(&bytes[..2], &[0xFF, 0xFE]);
        assert_eq!(bytes.len(), 2 + "a\nb\n".len() * 2);
    }

    #[test]
    fn convert_preserves_utf8_when_no_options_are_given() {
        let dir = TestDir::new("convert-copy");
        let input = dir.file("input.txt", b"line one\nline two\n");
        let output = dir.path("copy.txt");
        let (code, _) = run_cli(&["convert", &input, &output]).expect("convert");
        assert_eq!(code, 0);
        assert_eq!(
            fs::read(&output).expect("read copy"),
            b"line one\nline two\n"
        );
    }

    #[test]
    fn missing_file_reports_io_error() {
        let dir = TestDir::new("missing");
        let missing = dir.path("does-not-exist.txt");
        let error = run_cli(&["stats", &missing]).expect_err("missing file");
        assert_eq!(error.code(), "io_error");
        assert_eq!(error.exit_code(), 1);
    }

    #[test]
    fn config_path_prints_a_path() {
        let (code, text) = run_cli(&["config", "path"]).expect("config path");
        assert_eq!(code, 0);
        assert!(text.trim().ends_with("config.json"), "{text}");
    }

    #[test]
    fn clip_line_truncates_on_char_boundaries() {
        assert_eq!(clip_line("short", 10), "short");
        assert_eq!(clip_line("abcdef", 3), "abc…");
        assert_eq!(clip_line("你好世界", 2), "你好…");
    }

    #[test]
    fn rewrite_line_endings_normalizes_mixed_input() {
        use ferrite_core::LineEnding;
        assert_eq!(
            rewrite_line_endings("a\r\nb\nc\rd", LineEnding::Lf),
            "a\nb\nc\nd"
        );
        assert_eq!(
            rewrite_line_endings("a\r\nb\nc\rd", LineEnding::CrLf),
            "a\r\nb\r\nc\r\nd"
        );
        assert_eq!(rewrite_line_endings("a\r\nb", LineEnding::Cr), "a\rb");
    }

    #[test]
    fn execute_rejects_unknown_subcommand_through_parser() {
        let args: Vec<OsString> = vec![OsString::from("transform")];
        let error = parse(&args).expect_err("unknown subcommand");
        assert!(matches!(error, CliError::UnknownSubcommand(_)));
        assert_eq!(error.exit_code(), EXIT_USAGE);
        let invocation = parse(&[]).expect("empty args");
        assert_eq!(invocation, Invocation::Help);
    }
}
