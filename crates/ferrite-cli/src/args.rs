//! Command-line grammar for `ferrite-cli`.
//!
//! Parsing is hand-written and allocation-light so the binary starts without
//! pulling a parser framework into the dependency graph.

use std::ffi::OsString;
use std::path::PathBuf;

use ferrite_core::{Encoding, LineEnding, SearchOptions};

use crate::error::CliError;

/// Default size of the synthetic benchmark file, in MiB.
pub(crate) const DEFAULT_BENCH_SIZE_MIB: usize = 64;
/// Largest accepted synthetic benchmark file, in MiB.
pub(crate) const MAX_BENCH_SIZE_MIB: usize = 4096;

/// Result of parsing the full argument list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Invocation {
    Help,
    Version,
    Command(Command),
}

/// A parsed subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Info { files: Vec<PathBuf>, json: bool },
    Stats { file: PathBuf, json: bool },
    Search(SearchArgs),
    Convert(ConvertArgs),
    Bench(BenchArgs),
    Config(ConfigAction),
}

/// Arguments of the `search` subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchArgs {
    pub(crate) query: String,
    pub(crate) files: Vec<PathBuf>,
    pub(crate) options: SearchOptions,
    pub(crate) max_count: Option<usize>,
    pub(crate) json: bool,
    pub(crate) count_only: bool,
    pub(crate) files_with_matches: bool,
}

/// Arguments of the `convert` subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConvertArgs {
    pub(crate) input: PathBuf,
    pub(crate) output: PathBuf,
    pub(crate) encoding: Option<Encoding>,
    pub(crate) line_ending: Option<LineEnding>,
    pub(crate) quiet: bool,
}

/// Arguments of the `bench` subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BenchArgs {
    pub(crate) file: Option<PathBuf>,
    pub(crate) size_mib: usize,
    pub(crate) json: bool,
}

/// Action of the `config` subcommand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfigAction {
    Path,
    Show,
}

/// Parses `args` (without the program name) into an [`Invocation`].
pub(crate) fn parse(args: &[OsString]) -> Result<Invocation, CliError> {
    let Some(first) = args.first() else {
        return Ok(Invocation::Help);
    };
    let Some(name) = first.to_str() else {
        return Err(CliError::UnknownSubcommand(
            first.to_string_lossy().into_owned(),
        ));
    };
    let rest = args.get(1..).unwrap_or(&[]);
    match name {
        "-h" | "--help" | "help" => Ok(Invocation::Help),
        "-V" | "--version" | "version" => Ok(Invocation::Version),
        "info" => parse_info(rest),
        "stats" => parse_stats(rest),
        "search" => parse_search(rest),
        "convert" => parse_convert(rest),
        "bench" => parse_bench(rest),
        "config" => parse_config(rest),
        other => Err(CliError::UnknownSubcommand(other.to_owned())),
    }
}

/// Cursor over the raw argument list.
struct Cursor<'a> {
    args: &'a [OsString],
    index: usize,
}

impl<'a> Cursor<'a> {
    fn new(args: &'a [OsString]) -> Self {
        Self { args, index: 0 }
    }

    fn next_arg(&mut self) -> Option<&'a OsString> {
        let arg = self.args.get(self.index)?;
        self.index += 1;
        Some(arg)
    }

    /// Returns the value of `option`, borrowing it from `inline` or consuming
    /// the next argument.
    fn value_for(&mut self, option: &str, inline: Option<&str>) -> Result<String, CliError> {
        if let Some(value) = inline {
            return Ok(value.to_owned());
        }
        let Some(next) = self.next_arg() else {
            return Err(CliError::MissingValue(option.to_owned()));
        };
        next.to_str()
            .map(str::to_owned)
            .ok_or_else(|| CliError::NonUtf8Argument(next.to_string_lossy().into_owned()))
    }
}

/// One lexical token produced by [`next_token`].
enum Parsed<'a> {
    Positional(&'a OsString),
    Flag(&'a str, Option<&'a str>),
}

/// Splits `--name=value` into `("--name", Some("value"))`.
fn split_option(text: &str) -> (&str, Option<&str>) {
    if text.starts_with("--") {
        if let Some((name, value)) = text.split_once('=') {
            return (name, Some(value));
        }
    }
    (text, None)
}

fn next_token<'a>(cursor: &mut Cursor<'a>, positional_only: &mut bool) -> Option<Parsed<'a>> {
    let arg = cursor.next_arg()?;
    if *positional_only {
        return Some(Parsed::Positional(arg));
    }
    let Some(text) = arg.to_str() else {
        return Some(Parsed::Positional(arg));
    };
    if text == "--" {
        *positional_only = true;
        return cursor.next_arg().map(Parsed::Positional);
    }
    let (name, inline) = split_option(text);
    if !name.starts_with('-') || name == "-" {
        return Some(Parsed::Positional(arg));
    }
    Some(Parsed::Flag(name, inline))
}

fn reject_value(name: &str, inline: Option<&str>) -> Result<(), CliError> {
    if inline.is_some() {
        return Err(CliError::Usage(format!(
            "option `{name}` does not take a value"
        )));
    }
    Ok(())
}

fn invalid_value(option: &str, value: &str, expected: &'static str) -> CliError {
    CliError::InvalidValue {
        option: option.to_owned(),
        value: value.to_owned(),
        expected,
    }
}

/// Parses a decimal integer in `min..=max`.
fn parse_bounded_usize(
    option: &str,
    value: &str,
    min: usize,
    max: usize,
    expected: &'static str,
) -> Result<usize, CliError> {
    let parsed = value
        .trim()
        .parse::<usize>()
        .map_err(|_| invalid_value(option, value, expected))?;
    if parsed < min || parsed > max {
        return Err(invalid_value(option, value, expected));
    }
    Ok(parsed)
}

const ENCODING_NAMES: &str =
    "one of utf-8, utf-8-bom, utf-16le, utf-16be, gb18030, big5, shift_jis, euc-kr, windows-1252";

/// Parses an encoding name, accepting common aliases and ignoring case.
pub(crate) fn parse_encoding(option: &str, value: &str) -> Result<Encoding, CliError> {
    let normalized = value.trim().to_ascii_lowercase().replace('_', "-");
    let encoding = match normalized.as_str() {
        "utf-8" | "utf8" => Encoding::Utf8,
        "utf-8-bom" | "utf8-bom" | "utf8bom" | "utf-8-sig" => Encoding::Utf8Bom,
        "utf-16le" | "utf16le" | "utf-16-le" => Encoding::Utf16Le,
        "utf-16be" | "utf16be" | "utf-16-be" => Encoding::Utf16Be,
        "gb18030" | "gbk" | "gb2312" => Encoding::Gb18030,
        "big5" => Encoding::Big5,
        "shift-jis" | "shiftjis" | "sjis" => Encoding::ShiftJis,
        "euc-kr" | "euckr" => Encoding::EucKr,
        "windows-1252" | "windows1252" | "cp1252" => Encoding::Windows1252,
        _ => return Err(invalid_value(option, value, ENCODING_NAMES)),
    };
    Ok(encoding)
}

/// Parses a line-ending style name.
pub(crate) fn parse_line_ending(option: &str, value: &str) -> Result<LineEnding, CliError> {
    let normalized = value.trim().to_ascii_lowercase();
    let ending = match normalized.as_str() {
        "lf" | "unix" | "\\n" => LineEnding::Lf,
        "crlf" | "dos" | "windows" | "\\r\\n" => LineEnding::CrLf,
        "cr" | "mac" | "\\r" => LineEnding::Cr,
        _ => return Err(invalid_value(option, value, "one of lf, crlf, cr")),
    };
    Ok(ending)
}

fn parse_info(args: &[OsString]) -> Result<Invocation, CliError> {
    let mut json = false;
    let mut positionals: Vec<OsString> = Vec::new();
    let mut cursor = Cursor::new(args);
    let mut positional_only = false;
    while let Some(token) = next_token(&mut cursor, &mut positional_only) {
        match token {
            Parsed::Positional(arg) => positionals.push(arg.clone()),
            Parsed::Flag("-h" | "--help", _) => return Ok(Invocation::Help),
            Parsed::Flag("--json", inline) => {
                reject_value("--json", inline)?;
                json = true;
            }
            Parsed::Flag(name, _) => return Err(CliError::UnknownOption(name.to_owned())),
        }
    }
    if positionals.is_empty() {
        return Err(CliError::MissingArgument("FILE"));
    }
    let files = positionals.into_iter().map(PathBuf::from).collect();
    Ok(Invocation::Command(Command::Info { files, json }))
}

fn parse_stats(args: &[OsString]) -> Result<Invocation, CliError> {
    let mut json = false;
    let mut positionals: Vec<OsString> = Vec::new();
    let mut cursor = Cursor::new(args);
    let mut positional_only = false;
    while let Some(token) = next_token(&mut cursor, &mut positional_only) {
        match token {
            Parsed::Positional(arg) => positionals.push(arg.clone()),
            Parsed::Flag("-h" | "--help", _) => return Ok(Invocation::Help),
            Parsed::Flag("--json", inline) => {
                reject_value("--json", inline)?;
                json = true;
            }
            Parsed::Flag(name, _) => return Err(CliError::UnknownOption(name.to_owned())),
        }
    }
    let Some(file) = positionals.first() else {
        return Err(CliError::MissingArgument("FILE"));
    };
    if positionals.len() > 1 {
        return Err(CliError::Usage(format!(
            "stats accepts exactly one file, got {}",
            positionals.len()
        )));
    }
    Ok(Invocation::Command(Command::Stats {
        file: PathBuf::from(file),
        json,
    }))
}

fn parse_search(args: &[OsString]) -> Result<Invocation, CliError> {
    let mut options = SearchOptions::default();
    let mut max_count = None;
    let mut json = false;
    let mut count_only = false;
    let mut files_with_matches = false;
    let mut positionals: Vec<OsString> = Vec::new();
    let mut cursor = Cursor::new(args);
    let mut positional_only = false;

    while let Some(token) = next_token(&mut cursor, &mut positional_only) {
        match token {
            Parsed::Positional(arg) => positionals.push(arg.clone()),
            Parsed::Flag("-h" | "--help", _) => return Ok(Invocation::Help),
            Parsed::Flag("-s" | "--case-sensitive", inline) => {
                reject_value("--case-sensitive", inline)?;
                options.case_sensitive = true;
            }
            Parsed::Flag("-w" | "--whole-word", inline) => {
                reject_value("--whole-word", inline)?;
                options.whole_word = true;
            }
            Parsed::Flag("-E" | "--regex", inline) => {
                reject_value("--regex", inline)?;
                options.regex = true;
            }
            Parsed::Flag("-c" | "--count", inline) => {
                reject_value("--count", inline)?;
                count_only = true;
            }
            Parsed::Flag("-l" | "--files-with-matches", inline) => {
                reject_value("--files-with-matches", inline)?;
                files_with_matches = true;
            }
            Parsed::Flag("--json", inline) => {
                reject_value("--json", inline)?;
                json = true;
            }
            Parsed::Flag("-m" | "--max-count", inline) => {
                let raw = cursor.value_for("--max-count", inline)?;
                max_count = Some(parse_bounded_usize(
                    "--max-count",
                    &raw,
                    1,
                    usize::MAX,
                    "a positive integer",
                )?);
            }
            Parsed::Flag(name, _) => return Err(CliError::UnknownOption(name.to_owned())),
        }
    }

    if count_only && files_with_matches {
        return Err(CliError::Usage(
            "`--count` and `--files-with-matches` cannot be combined".to_owned(),
        ));
    }
    if json && (count_only || files_with_matches) {
        return Err(CliError::Usage(
            "`--json` cannot be combined with `--count` or `--files-with-matches`".to_owned(),
        ));
    }
    let mut positionals = positionals.into_iter();
    let Some(query_arg) = positionals.next() else {
        return Err(CliError::MissingArgument("QUERY"));
    };
    let query = query_arg
        .to_str()
        .ok_or_else(|| CliError::NonUtf8Argument(query_arg.to_string_lossy().into_owned()))?
        .to_owned();
    if query.is_empty() {
        return Err(CliError::Usage("search query must not be empty".to_owned()));
    }
    let files: Vec<PathBuf> = positionals.map(PathBuf::from).collect();
    if files.is_empty() {
        return Err(CliError::MissingArgument("FILE"));
    }
    Ok(Invocation::Command(Command::Search(SearchArgs {
        query,
        files,
        options,
        max_count,
        json,
        count_only,
        files_with_matches,
    })))
}

fn parse_convert(args: &[OsString]) -> Result<Invocation, CliError> {
    let mut encoding = None;
    let mut line_ending = None;
    let mut quiet = false;
    let mut positionals: Vec<OsString> = Vec::new();
    let mut cursor = Cursor::new(args);
    let mut positional_only = false;

    while let Some(token) = next_token(&mut cursor, &mut positional_only) {
        match token {
            Parsed::Positional(arg) => positionals.push(arg.clone()),
            Parsed::Flag("-h" | "--help", _) => return Ok(Invocation::Help),
            Parsed::Flag("-q" | "--quiet", inline) => {
                reject_value("--quiet", inline)?;
                quiet = true;
            }
            Parsed::Flag("--encoding", inline) => {
                let raw = cursor.value_for("--encoding", inline)?;
                encoding = Some(parse_encoding("--encoding", &raw)?);
            }
            Parsed::Flag("--line-ending", inline) => {
                let raw = cursor.value_for("--line-ending", inline)?;
                line_ending = Some(parse_line_ending("--line-ending", &raw)?);
            }
            Parsed::Flag(name, _) => return Err(CliError::UnknownOption(name.to_owned())),
        }
    }

    let mut positionals = positionals.into_iter();
    let Some(input) = positionals.next() else {
        return Err(CliError::MissingArgument("INPUT"));
    };
    let Some(output) = positionals.next() else {
        return Err(CliError::MissingArgument("OUTPUT"));
    };
    if let Some(extra) = positionals.next() {
        return Err(CliError::Usage(format!(
            "unexpected argument `{}`",
            extra.to_string_lossy()
        )));
    }
    Ok(Invocation::Command(Command::Convert(ConvertArgs {
        input: PathBuf::from(input),
        output: PathBuf::from(output),
        encoding,
        line_ending,
        quiet,
    })))
}

fn parse_bench(args: &[OsString]) -> Result<Invocation, CliError> {
    let mut file: Option<PathBuf> = None;
    let mut size_mib = DEFAULT_BENCH_SIZE_MIB;
    let mut json = false;
    let mut cursor = Cursor::new(args);
    let mut positional_only = false;

    while let Some(token) = next_token(&mut cursor, &mut positional_only) {
        match token {
            Parsed::Positional(arg) => {
                if file.is_some() {
                    return Err(CliError::Usage(format!(
                        "bench accepts at most one file, got extra `{}`",
                        arg.to_string_lossy()
                    )));
                }
                file = Some(PathBuf::from(arg));
            }
            Parsed::Flag("-h" | "--help", _) => return Ok(Invocation::Help),
            Parsed::Flag("--json", inline) => {
                reject_value("--json", inline)?;
                json = true;
            }
            Parsed::Flag("--size-mib", inline) => {
                let raw = cursor.value_for("--size-mib", inline)?;
                size_mib = parse_bounded_usize(
                    "--size-mib",
                    &raw,
                    1,
                    MAX_BENCH_SIZE_MIB,
                    "an integer between 1 and 4096",
                )?;
            }
            Parsed::Flag(name, _) => return Err(CliError::UnknownOption(name.to_owned())),
        }
    }
    Ok(Invocation::Command(Command::Bench(BenchArgs {
        file,
        size_mib,
        json,
    })))
}

fn parse_config(args: &[OsString]) -> Result<Invocation, CliError> {
    let mut positionals: Vec<OsString> = Vec::new();
    let mut cursor = Cursor::new(args);
    let mut positional_only = false;
    while let Some(token) = next_token(&mut cursor, &mut positional_only) {
        match token {
            Parsed::Positional(arg) => positionals.push(arg.clone()),
            Parsed::Flag("-h" | "--help", _) => return Ok(Invocation::Help),
            Parsed::Flag(name, _) => return Err(CliError::UnknownOption(name.to_owned())),
        }
    }
    let Some(action) = positionals.first() else {
        return Err(CliError::MissingArgument("path|show"));
    };
    if positionals.len() > 1 {
        let extra = positionals
            .get(1)
            .map_or_else(String::new, |arg| arg.to_string_lossy().into_owned());
        return Err(CliError::Usage(format!("unexpected argument `{extra}`")));
    }
    let action = match action.to_str() {
        Some("path") => ConfigAction::Path,
        Some("show") => ConfigAction::Show,
        other => {
            return Err(CliError::Usage(format!(
                "unknown config action `{}`; expected `path` or `show`",
                other.unwrap_or("<non-UTF-8>")
            )))
        }
    };
    Ok(Invocation::Command(Command::Config(action)))
}

/// Help text printed by `ferrite-cli --help`.
pub(crate) const HELP: &str = "\
Ferrite CLI - headless companion for the Ferrite text editor

USAGE:
    ferrite-cli <COMMAND> [OPTIONS]

COMMANDS:
    info <FILE>...                Show file metadata (encoding, endings, size, lines)
    stats <FILE>                  Count bytes, lines, characters and words
    search [OPTIONS] <QUERY> <FILE>...
                                  Search files and print path:line:column matches
    convert [OPTIONS] <INPUT> <OUTPUT>
                                  Re-encode text and/or rewrite line endings
    bench [OPTIONS] [FILE]        Measure open, scan, viewport, random access, search
    config <path|show>            Print the configuration path or effective settings
    help                          Show this help text

GLOBAL OPTIONS:
    -h, --help                    Show this help text
    -V, --version                 Print version information

INFO / STATS:
    --json                        Emit JSON (info: object for one file, array otherwise)

SEARCH:
    -s, --case-sensitive          Match case (default: case-insensitive)
    -w, --whole-word              Match whole words only
    -E, --regex                   Treat QUERY as a regular expression
    -m, --max-count <N>           Stop after N matches per file
    -c, --count                   Print only the number of matches per file
    -l, --files-with-matches      Print only file names containing a match
    --json                        Emit one JSON object per match (NDJSON)

CONVERT:
    --encoding <NAME>             utf-8, utf-8-bom, utf-16le, utf-16be, gb18030,
                                  big5, shift_jis, euc-kr, windows-1252
    --line-ending <STYLE>         lf, crlf or cr
    -q, --quiet                   Suppress the summary line

BENCH:
    --size-mib <N>                Generated sample size when no FILE is given
                                  (default: 64, range 1..=4096)
    --json                        Emit a JSON object

EXIT CODES:
    0  success (search: at least one match)
    1  runtime failure (search: no matches)
    2  invalid command line
";

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn top_level_help_version_and_unknown() {
        assert_eq!(parse(&args(&[])).expect("empty"), Invocation::Help);
        assert_eq!(parse(&args(&["--help"])).expect("help"), Invocation::Help);
        assert_eq!(parse(&args(&["-V"])).expect("version"), Invocation::Version);
        assert!(matches!(
            parse(&args(&["frobnicate"])),
            Err(CliError::UnknownSubcommand(name)) if name == "frobnicate"
        ));
    }

    #[test]
    fn info_requires_files_and_accepts_json() {
        let parsed = parse(&args(&["info", "--json", "a.txt", "b.txt"])).expect("parse");
        assert_eq!(
            parsed,
            Invocation::Command(Command::Info {
                files: vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")],
                json: true,
            })
        );
        assert!(matches!(
            parse(&args(&["info"])),
            Err(CliError::MissingArgument("FILE"))
        ));
        assert!(matches!(
            parse(&args(&["info", "--bogus", "a.txt"])),
            Err(CliError::UnknownOption(name)) if name == "--bogus"
        ));
    }

    #[test]
    fn stats_accepts_one_file() {
        assert_eq!(
            parse(&args(&["stats", "notes.md"])).expect("stats"),
            Invocation::Command(Command::Stats {
                file: PathBuf::from("notes.md"),
                json: false,
            })
        );
        assert!(matches!(
            parse(&args(&["stats", "a", "b"])),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn search_parses_flags_and_positionals() {
        let parsed = parse(&args(&[
            "search",
            "-s",
            "-w",
            "-E",
            "--max-count=3",
            "needle",
            "a.txt",
            "b.txt",
        ]))
        .expect("parse");
        let Invocation::Command(Command::Search(search)) = parsed else {
            panic!("expected search command");
        };
        assert_eq!(search.query, "needle");
        assert_eq!(
            search.files,
            vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")]
        );
        assert!(search.options.case_sensitive);
        assert!(search.options.whole_word);
        assert!(search.options.regex);
        assert_eq!(search.max_count, Some(3));
        assert!(!search.json && !search.count_only && !search.files_with_matches);
    }

    #[test]
    fn search_validates_arguments() {
        assert!(matches!(
            parse(&args(&["search", "--max-count"])),
            Err(CliError::MissingValue(name)) if name == "--max-count"
        ));
        assert!(matches!(
            parse(&args(&["search", "-m", "0", "q", "f"])),
            Err(CliError::InvalidValue { .. })
        ));
        assert!(matches!(
            parse(&args(&["search", "q"])),
            Err(CliError::MissingArgument("FILE"))
        ));
        assert!(matches!(
            parse(&args(&["search", "", "f"])),
            Err(CliError::Usage(_))
        ));
        assert!(matches!(
            parse(&args(&[
                "search",
                "--count",
                "--files-with-matches",
                "q",
                "f"
            ])),
            Err(CliError::Usage(_))
        ));
        assert!(matches!(
            parse(&args(&["search", "--json", "--count", "q", "f"])),
            Err(CliError::Usage(_))
        ));
        assert!(matches!(
            parse(&args(&["search", "--json=1", "q", "f"])),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn search_double_dash_allows_dash_prefixed_query() {
        let parsed = parse(&args(&["search", "--", "-needle", "file.txt"])).expect("parse");
        let Invocation::Command(Command::Search(search)) = parsed else {
            panic!("expected search command");
        };
        assert_eq!(search.query, "-needle");
        assert_eq!(search.files, vec![PathBuf::from("file.txt")]);
    }

    #[test]
    fn convert_parses_encodings_and_line_endings() {
        let parsed = parse(&args(&[
            "convert",
            "--encoding",
            "UTF-16LE",
            "--line-ending=crlf",
            "--quiet",
            "in.txt",
            "out.txt",
        ]))
        .expect("parse");
        assert_eq!(
            parsed,
            Invocation::Command(Command::Convert(ConvertArgs {
                input: PathBuf::from("in.txt"),
                output: PathBuf::from("out.txt"),
                encoding: Some(Encoding::Utf16Le),
                line_ending: Some(LineEnding::CrLf),
                quiet: true,
            }))
        );
    }

    #[test]
    fn encoding_and_line_ending_aliases() {
        for (text, expected) in [
            ("utf-8", Encoding::Utf8),
            ("utf8", Encoding::Utf8),
            ("UTF-8-BOM", Encoding::Utf8Bom),
            ("utf16be", Encoding::Utf16Be),
            ("gbk", Encoding::Gb18030),
            ("Shift_JIS", Encoding::ShiftJis),
            ("cp1252", Encoding::Windows1252),
            ("euc_kr", Encoding::EucKr),
        ] {
            assert_eq!(
                parse_encoding("--encoding", text).expect(text),
                expected,
                "{text}"
            );
        }
        assert!(matches!(
            parse_encoding("--encoding", "ebcdic"),
            Err(CliError::InvalidValue { .. })
        ));
        for (text, expected) in [
            ("lf", LineEnding::Lf),
            ("CRLF", LineEnding::CrLf),
            ("cr", LineEnding::Cr),
            ("windows", LineEnding::CrLf),
        ] {
            assert_eq!(
                parse_line_ending("--line-ending", text).expect(text),
                expected,
                "{text}"
            );
        }
        assert!(matches!(
            parse_line_ending("--line-ending", "lfcr"),
            Err(CliError::InvalidValue { .. })
        ));
    }

    #[test]
    fn convert_requires_both_paths() {
        assert!(matches!(
            parse(&args(&["convert", "only-input.txt"])),
            Err(CliError::MissingArgument("OUTPUT"))
        ));
        assert!(matches!(
            parse(&args(&["convert", "a", "b", "c"])),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn bench_defaults_and_bounds() {
        assert_eq!(
            parse(&args(&["bench"])).expect("bench"),
            Invocation::Command(Command::Bench(BenchArgs {
                file: None,
                size_mib: DEFAULT_BENCH_SIZE_MIB,
                json: false,
            }))
        );
        assert_eq!(
            parse(&args(&["bench", "--size-mib=8", "--json", "sample.txt"])).expect("bench"),
            Invocation::Command(Command::Bench(BenchArgs {
                file: Some(PathBuf::from("sample.txt")),
                size_mib: 8,
                json: true,
            }))
        );
        assert!(matches!(
            parse(&args(&["bench", "--size-mib", "0"])),
            Err(CliError::InvalidValue { .. })
        ));
        assert!(matches!(
            parse(&args(&["bench", "a.txt", "b.txt"])),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn config_actions() {
        assert_eq!(
            parse(&args(&["config", "path"])).expect("config path"),
            Invocation::Command(Command::Config(ConfigAction::Path))
        );
        assert_eq!(
            parse(&args(&["config", "show"])).expect("config show"),
            Invocation::Command(Command::Config(ConfigAction::Show))
        );
        assert!(matches!(
            parse(&args(&["config"])),
            Err(CliError::MissingArgument(_))
        ));
        assert!(matches!(
            parse(&args(&["config", "edit"])),
            Err(CliError::Usage(_))
        ));
    }
}
