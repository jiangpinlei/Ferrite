//! Formatting and minification for structured text documents.
//!
//! The module handles the JSON family — JSON, JSONC (comments and trailing
//! commas), JSON5 (single quotes, unquoted keys, hexadecimal numbers) and
//! JSON Lines/NDJSON — as well as XML and HTML markup. Formatting never
//! changes the meaning of a document: strings, numbers and keys keep their
//! original spelling, comments in JSONC/JSON5 are preserved, and JSON Lines
//! records stay in order. Minification removes comments and insignificant
//! whitespace.
//!
//! ```
//! use ferrite_text_tools::format::{format_document, FormatKind, FormatOptions};
//!
//! let options = FormatOptions {
//!     indent_width: 2,
//!     indent_with_tabs: false,
//!     eol: "\n",
//! };
//! let formatted = format_document(FormatKind::Json, r#"{"a":[1,2]}"#, &options)?;
//! assert_eq!(formatted, "{\n  \"a\": [\n    1,\n    2\n  ]\n}");
//! # Ok::<(), ferrite_text_tools::format::FormatError>(())
//! ```

mod json;
mod markup;
mod sql;

use std::fmt;

use thiserror::Error;

pub use json::{format_json, format_json_lines, minify_json, minify_json_lines};
pub use markup::{format_markup, minify_markup};
pub use sql::{format_sql, minify_sql};

/// Document families supported by the formatter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatKind {
    /// A single JSON, JSONC or JSON5 document (with JSON Lines fallback).
    Json,
    /// JSON Lines / NDJSON: one JSON value per non-empty line.
    JsonLines,
    /// XML or HTML markup.
    Markup,
    /// SQL statements (clause-oriented line breaks and indentation).
    Sql,
}

/// Formatting preferences applied while re-indenting a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions<'a> {
    /// Number of columns per indentation level when spaces are used.
    pub indent_width: usize,
    /// Indent with a tab character instead of spaces.
    pub indent_with_tabs: bool,
    /// Line ending inserted between output lines, for example `"\n"` or
    /// `"\r\n"`.
    pub eol: &'a str,
}

impl FormatOptions<'_> {
    /// Returns the string used for one indentation level.
    pub(crate) fn indent_unit(&self) -> String {
        if self.indent_with_tabs {
            "\t".to_owned()
        } else {
            " ".repeat(self.indent_width.clamp(1, 16))
        }
    }
}

/// Errors returned when a document cannot be formatted or minified.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FormatError {
    /// The input is not syntactically valid for its format.
    #[error("第 {line} 行第 {column} 列：{message}")]
    Syntax {
        /// One-based line number of the offending token.
        line: usize,
        /// One-based column (in characters) of the offending token.
        column: usize,
        /// Human-readable description of the problem.
        message: String,
    },
    /// The document type has no formatter.
    #[error("不支持格式化此文件类型：{0}")]
    Unsupported(String),
}

impl FormatError {
    /// Returns a stable, machine-readable error code.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Syntax { .. } => "format.syntax",
            Self::Unsupported(_) => "format.unsupported",
        }
    }
}

impl fmt::Display for FormatKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Json => "JSON",
            Self::JsonLines => "JSON Lines",
            Self::Markup => "XML/HTML",
            Self::Sql => "SQL",
        })
    }
}

/// Selects the formatter matching a language id and optional file name.
///
/// JSON Lines files are recognised by their `.jsonl` / `.ndjson` extension;
/// every other JSON-family file uses [`FormatKind::Json`], which falls back
/// to JSON Lines formatting when the document is not a single JSON value.
#[must_use]
pub fn detect_kind(language_id: &str, file_name: Option<&str>) -> Option<FormatKind> {
    match language_id {
        "json" => {
            let name = file_name.unwrap_or_default().to_ascii_lowercase();
            if name.ends_with(".jsonl") || name.ends_with(".ndjson") {
                Some(FormatKind::JsonLines)
            } else {
                Some(FormatKind::Json)
            }
        }
        "xml" | "html" => Some(FormatKind::Markup),
        "sql" => Some(FormatKind::Sql),
        _ => None,
    }
}

/// Formats `text` according to `kind` using `options`.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] when the input contains a syntax error for
/// its format.
pub fn format_document(
    kind: FormatKind,
    text: &str,
    options: &FormatOptions<'_>,
) -> Result<String, FormatError> {
    format_document_detailed(kind, text, options).map(|(out, _)| out)
}

/// Like [`format_document`], also reporting whether truncated-tail recovery
/// was applied to produce the output.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] when the input cannot be formatted.
pub fn format_document_detailed(
    kind: FormatKind,
    text: &str,
    options: &FormatOptions<'_>,
) -> Result<(String, bool), FormatError> {
    match kind {
        FormatKind::Json => {
            let single_error = match json::format_single_json(text, options) {
                Ok(out) => return Ok((out, false)),
                Err(error) => error,
            };
            // A `.json` file holding one value per line (JSON Lines) keeps its
            // per-record layout when every non-empty line parses on its own.
            if has_multiple_non_empty_lines(text) {
                if let Ok(formatted) = format_json_lines(text, options) {
                    return Ok((formatted, false));
                }
            }
            if let Ok(sequence) = json::format_sequence_json(text, options) {
                return Ok((sequence, false));
            }
            if let Some(repaired) = json::format_recovered_json(text, options) {
                return Ok((repaired, true));
            }
            Err(single_error)
        }
        FormatKind::JsonLines => format_json_lines(text, options).map(|out| (out, false)),
        FormatKind::Markup => format_markup(text, options).map(|out| (out, false)),
        FormatKind::Sql => format_sql(text, options).map(|out| (out, false)),
    }
}

/// Minifies `text` according to `kind`, removing comments and insignificant
/// whitespace and joining output lines with `eol`.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] when the input contains a syntax error for
/// its format.
pub fn minify_document(kind: FormatKind, text: &str, eol: &str) -> Result<String, FormatError> {
    minify_document_detailed(kind, text, eol).map(|(out, _)| out)
}

/// Like [`minify_document`], also reporting whether truncated-tail recovery
/// was applied.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] when the input cannot be minified.
pub fn minify_document_detailed(
    kind: FormatKind,
    text: &str,
    eol: &str,
) -> Result<(String, bool), FormatError> {
    match kind {
        FormatKind::Json => {
            let single_error = match json::minify_single_json(text) {
                Ok(out) => return Ok((out, false)),
                Err(error) => error,
            };
            if has_multiple_non_empty_lines(text) {
                if let Ok(minified) = minify_json_lines(text, eol) {
                    return Ok((minified, false));
                }
            }
            if let Ok(sequence) = json::minify_sequence_json(text) {
                return Ok((sequence, false));
            }
            if let Some(repaired) = json::minify_recovered_json(text) {
                return Ok((repaired, true));
            }
            Err(single_error)
        }
        FormatKind::JsonLines => minify_json_lines(text, eol).map(|out| (out, false)),
        FormatKind::Markup => minify_markup(text, eol).map(|out| (out, false)),
        FormatKind::Sql => Ok((minify_sql(text), false)),
    }
}

fn has_multiple_non_empty_lines(text: &str) -> bool {
    text.lines().filter(|line| !line.trim().is_empty()).count() > 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> FormatOptions<'static> {
        FormatOptions {
            indent_width: 2,
            indent_with_tabs: false,
            eol: "\n",
        }
    }

    #[test]
    fn detects_formatter_by_language_and_extension() {
        assert_eq!(
            detect_kind("json", Some("package.json")),
            Some(FormatKind::Json)
        );
        assert_eq!(
            detect_kind("json", Some("events.jsonl")),
            Some(FormatKind::JsonLines)
        );
        assert_eq!(
            detect_kind("json", Some("TRACE.NDJSON")),
            Some(FormatKind::JsonLines)
        );
        assert_eq!(
            detect_kind("html", Some("index.html")),
            Some(FormatKind::Markup)
        );
        assert_eq!(
            detect_kind("xml", Some("pom.xml")),
            Some(FormatKind::Markup)
        );
        assert_eq!(detect_kind("sql", Some("dump.sql")), Some(FormatKind::Sql));
        assert_eq!(detect_kind("rust", Some("main.rs")), None);
        assert_eq!(detect_kind("plain", None), None);
    }

    #[test]
    fn json_lines_layout_in_a_json_file_falls_back_to_line_formatting() {
        let text = "{\"a\":1}\n{\"b\":[2,3]}\n";
        let formatted = format_document(FormatKind::Json, text, &options()).expect("format");
        assert_eq!(
            formatted,
            "{\n  \"a\": 1\n}\n{\n  \"b\": [\n    2,\n    3\n  ]\n}"
        );
        let minified = minify_document(FormatKind::Json, text, "\n").expect("minify");
        assert_eq!(minified, "{\"a\":1}\n{\"b\":[2,3]}");
    }

    #[test]
    fn broken_json_reports_the_single_document_error() {
        let error =
            format_document(FormatKind::Json, r#"{"a": @bad}"#, &options()).expect_err("must fail");
        assert_eq!(error.code(), "format.syntax");
        assert!(error.to_string().contains("第 1 行"), "{error}");
    }

    #[test]
    fn truncated_json_tail_is_completed_automatically() {
        // Reproduces a file cut off mid-string inside nested arrays/objects.
        let text = "{\r\n  \"items\": [\r\n    {\r\n      \"name\": \"ok\"\r\n    }\r\n  ],\r\n  \"font\": {\r\n    \"underline\": \"underli";
        let (formatted, recovered) =
            format_document_detailed(FormatKind::Json, text, &options()).expect("recover");
        assert!(recovered);
        assert!(formatted.contains("\"name\": \"ok\""), "{formatted}");
        assert!(formatted.trim_end().ends_with('}'), "{formatted}");
        // The repaired output itself must parse cleanly without recovery.
        let (again, again_recovered) =
            format_document_detailed(FormatKind::Json, &formatted, &options()).expect("reparse");
        assert!(!again_recovered);
        assert_eq!(again, formatted);
    }

    #[test]
    fn multiple_top_level_values_format_as_a_sequence() {
        let text =
            "{\r\n  \"label\": \"机台\"\r\n},\r\n\r\n{\r\n    \"head\": {\"status\": 1}\r\n}";
        let formatted = format_document(FormatKind::Json, text, &options()).expect("sequence");
        assert_eq!(
            formatted,
            "{\n  \"label\": \"机台\"\n},\n{\n  \"head\": {\n    \"status\": 1\n  }\n}"
        );
        let minified = minify_document(FormatKind::Json, text, "\n").expect("minify sequence");
        assert_eq!(minified, r#"{"label":"机台"},{"head":{"status":1}}"#);
    }

    #[test]
    fn sql_formats_clauses_and_minifies_safely() {
        let sql = "SELECT id, name FROM users WHERE age >= 18 AND city = 'Beijing' ORDER BY id DESC LIMIT 10;";
        let formatted = format_document(FormatKind::Sql, sql, &options()).expect("sql format");
        assert!(formatted.contains("\nFROM"), "{formatted}");
        assert!(formatted.contains("\nWHERE"), "{formatted}");
        assert!(formatted.contains("\nORDER BY"), "{formatted}");
        assert!(formatted.ends_with(';'), "{formatted}");
        let minified = minify_document(
            FormatKind::Sql,
            "SELECT  a,  b  FROM t -- comment\n WHERE a = 1;",
            "\n",
        )
        .expect("sql minify");
        assert_eq!(minified, "SELECT a, b FROM t WHERE a = 1;");
    }
}
