//! # ferrite-text-tools
//!
//! Reference plugin for Ferrite. It demonstrates how a native plugin depends
//! only on [`ferrite_plugin`] (never on GUI code) and contributes commands that
//! automatically appear in Ferrite's command palette:
//!
//! - **文档统计** (`plugin.text_tools.statistics`) — lines, words, characters,
//!   bytes and caret line.
//! - **排序行** (`plugin.text_tools.sort_lines`) — sorts all lines
//!   lexicographically.
//! - **清理行尾空白** (`plugin.text_tools.trim_trailing_whitespace`) — removes
//!   trailing spaces and tabs while preserving the document's line endings.
//!
//! The crate also exposes the [`format`] module used by the editor to pretty
//! print and minify JSON-family documents (JSON, JSONC, JSON5, JSON Lines) and
//! XML/HTML markup.
//!
//! ## Example
//!
//! ```
//! use ferrite_plugin::{CommandRegistry, Plugin, PluginContext};
//! use ferrite_text_tools::TextToolsPlugin;
//!
//! # struct Mock { text: String, message: String }
//! # impl PluginContext for Mock {
//! #     fn active_text(&self) -> Option<String> { Some(self.text.clone()) }
//! #     fn active_path(&self) -> Option<std::path::PathBuf> { None }
//! #     fn active_line(&self) -> Option<usize> { Some(1) }
//! #     fn replace_active_text(&mut self, text: &str) { self.text = text.to_owned(); }
//! #     fn insert_into_active(&mut self, text: &str) { self.text.push_str(text); }
//! #     fn open_path(&mut self, _: &std::path::Path) {}
//! #     fn set_status_message(&mut self, message: &str) { self.message = message.to_owned(); }
//! # }
//! let mut registry = CommandRegistry::new();
//! TextToolsPlugin::new().register(&mut registry)?;
//! let mut ctx = Mock { text: "b\na\n".to_owned(), message: String::new() };
//! registry.execute("plugin.text_tools.sort_lines", &mut ctx);
//! assert_eq!(ctx.text, "a\nb\n");
//! # Ok::<(), ferrite_plugin::PluginError>(())
//! ```

#![deny(missing_docs)]

pub mod format;

use std::path::Path;

use ferrite_plugin::{
    Command, CommandRegistry, Plugin, PluginContext, PluginError, PluginManifest,
};

/// Plugin id used by the host for settings and diagnostics.
pub const PLUGIN_ID: &str = "ferrite.text_tools";

/// Reference plugin with small, dependency-free text utilities.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextToolsPlugin;

impl TextToolsPlugin {
    /// Creates a new instance of the plugin.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Returns the plugin manifest.
    #[must_use]
    pub fn manifest(&self) -> PluginManifest {
        PluginManifest::new(PLUGIN_ID, "文本工具", env!("CARGO_PKG_VERSION"))
            .with_description("文档统计、行排序与行尾空白清理")
            .with_author("Ferrite Contributors")
    }
}

impl<C: PluginContext> Plugin<C> for TextToolsPlugin {
    fn manifest(&self) -> PluginManifest {
        TextToolsPlugin::manifest(self)
    }

    fn register(&self, registry: &mut CommandRegistry<C>) -> Result<(), PluginError> {
        registry.register(Command::new(
            "plugin.text_tools.statistics",
            "文档统计",
            "文本工具",
            None,
            |ctx: &mut C| {
                let Some(text) = ctx.active_text() else {
                    ctx.set_status_message("没有打开的文档");
                    return;
                };
                let stats = analyze(&text);
                let line = ctx.active_line().unwrap_or(1);
                ctx.set_status_message(&format!(
                    "统计：{} 行 · {} 词 · {} 字符 · {} 字节 · 光标位于第 {} 行",
                    stats.lines, stats.words, stats.chars, stats.bytes, line
                ));
            },
        ))?;

        registry.register(Command::new(
            "plugin.text_tools.sort_lines",
            "排序行（字典序）",
            "文本工具",
            None,
            |ctx: &mut C| {
                let Some(text) = ctx.active_text() else {
                    ctx.set_status_message("没有打开的文档");
                    return;
                };
                let (eol, trailing_newline) = detect_layout(&text);
                let mut lines: Vec<&str> = text.lines().collect();
                let count = lines.len();
                lines.sort_unstable();
                let mut result = lines.join(eol);
                if trailing_newline {
                    result.push_str(eol);
                }
                ctx.replace_active_text(&result);
                ctx.set_status_message(&format!("已按字典序排序 {count} 行"));
            },
        ))?;

        registry.register(Command::new(
            "plugin.text_tools.trim_trailing_whitespace",
            "清理行尾空白",
            "文本工具",
            None,
            |ctx: &mut C| {
                let Some(text) = ctx.active_text() else {
                    ctx.set_status_message("没有打开的文档");
                    return;
                };
                let (cleaned, changed) = trim_trailing_whitespace(&text);
                if changed == 0 {
                    ctx.set_status_message("没有需要清理的行尾空白");
                } else {
                    ctx.replace_active_text(&cleaned);
                    ctx.set_status_message(&format!("已清理 {changed} 行的行尾空白"));
                }
            },
        ))?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TextStats {
    lines: usize,
    words: usize,
    chars: usize,
    bytes: usize,
}

fn analyze(text: &str) -> TextStats {
    let lines = if text.is_empty() {
        1
    } else {
        text.bytes().filter(|byte| *byte == b'\n').count() + 1
    };
    TextStats {
        lines,
        words: text.split_whitespace().count(),
        chars: text.chars().count(),
        bytes: text.len(),
    }
}

/// Detects the dominant newline style and whether the text ends with one.
fn detect_layout(text: &str) -> (&'static str, bool) {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count().saturating_sub(crlf);
    let eol = if crlf > 0 && crlf >= lf { "\r\n" } else { "\n" };
    let trailing = text.ends_with('\n') || text.ends_with('\r');
    (eol, trailing)
}

/// Removes trailing spaces/tabs from each line, preserving CRLF/LF endings.
/// Returns the cleaned text and the number of lines that changed.
fn trim_trailing_whitespace(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut changed = 0usize;
    for segment in text.split_inclusive('\n') {
        let (body, ending): (&str, &str) = if let Some(stripped) = segment.strip_suffix("\r\n") {
            (stripped, "\r\n")
        } else if let Some(stripped) = segment.strip_suffix('\n') {
            (stripped, "\n")
        } else {
            (segment, "")
        };
        let trimmed = body.trim_end_matches([' ', '\t']);
        if trimmed.len() != body.len() {
            changed += 1;
        }
        out.push_str(trimmed);
        out.push_str(ending);
    }
    (out, changed)
}

/// Returns `true` when the path ends with a markdown extension (helper used in
/// documentation examples and host integrations).
#[must_use]
pub fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[derive(Default)]
    struct MockContext {
        text: Option<String>,
        path: Option<PathBuf>,
        line: Option<usize>,
        message: String,
        inserted: String,
        replaced: Option<String>,
    }

    impl PluginContext for MockContext {
        fn active_text(&self) -> Option<String> {
            self.text.clone()
        }
        fn active_path(&self) -> Option<PathBuf> {
            self.path.clone()
        }
        fn active_line(&self) -> Option<usize> {
            self.line
        }
        fn replace_active_text(&mut self, text: &str) {
            self.text = Some(text.to_owned());
            self.replaced = Some(text.to_owned());
        }
        fn insert_into_active(&mut self, text: &str) {
            self.inserted.push_str(text);
        }
        fn open_path(&mut self, path: &Path) {
            self.path = Some(path.to_path_buf());
        }
        fn set_status_message(&mut self, message: &str) {
            self.message = message.to_owned();
        }
    }

    fn registry() -> CommandRegistry<MockContext> {
        let mut registry = CommandRegistry::new();
        TextToolsPlugin::new()
            .register(&mut registry)
            .expect("register plugin");
        registry
    }

    #[test]
    fn registers_three_commands_and_manifest() {
        let registry = registry();
        assert_eq!(registry.len(), 3);
        assert!(registry.contains("plugin.text_tools.statistics"));
        assert!(registry.contains("plugin.text_tools.sort_lines"));
        assert!(registry.contains("plugin.text_tools.trim_trailing_whitespace"));
        let manifest = TextToolsPlugin.manifest();
        assert_eq!(manifest.id, PLUGIN_ID);
        assert_eq!(manifest.name, "文本工具");
    }

    #[test]
    fn statistics_command_reports_counts() {
        let registry = registry();
        let mut ctx = MockContext {
            text: Some("hello world\nsecond line".to_owned()),
            line: Some(2),
            ..MockContext::default()
        };
        assert!(registry.execute("plugin.text_tools.statistics", &mut ctx));
        assert!(ctx.message.contains("2 行"));
        assert!(ctx.message.contains("4 词"));
        assert!(ctx.message.contains("第 2 行"));
    }

    #[test]
    fn statistics_handles_missing_document() {
        let registry = registry();
        let mut ctx = MockContext::default();
        assert!(registry.execute("plugin.text_tools.statistics", &mut ctx));
        assert_eq!(ctx.message, "没有打开的文档");
    }

    #[test]
    fn sort_lines_preserves_crlf_and_trailing_newline() {
        let registry = registry();
        let mut ctx = MockContext {
            text: Some("cherry\r\napple\r\nbanana\r\n".to_owned()),
            ..MockContext::default()
        };
        assert!(registry.execute("plugin.text_tools.sort_lines", &mut ctx));
        assert_eq!(ctx.text.as_deref(), Some("apple\r\nbanana\r\ncherry\r\n"));
        assert!(ctx.message.contains("3 行"));
    }

    #[test]
    fn sort_lines_without_trailing_newline() {
        let registry = registry();
        let mut ctx = MockContext {
            text: Some("b\na".to_owned()),
            ..MockContext::default()
        };
        assert!(registry.execute("plugin.text_tools.sort_lines", &mut ctx));
        assert_eq!(ctx.text.as_deref(), Some("a\nb"));
    }

    #[test]
    fn trim_trailing_whitespace_preserves_endings_and_last_line() {
        let registry = registry();
        let mut ctx = MockContext {
            text: Some("a  \r\nb\t\nc   ".to_owned()),
            ..MockContext::default()
        };
        assert!(registry.execute("plugin.text_tools.trim_trailing_whitespace", &mut ctx));
        assert_eq!(ctx.text.as_deref(), Some("a\r\nb\nc"));
        assert!(ctx.message.contains("3 行"));
    }

    #[test]
    fn trim_trailing_whitespace_reports_no_change() {
        let registry = registry();
        let mut ctx = MockContext {
            text: Some("clean\nlines\n".to_owned()),
            ..MockContext::default()
        };
        assert!(registry.execute("plugin.text_tools.trim_trailing_whitespace", &mut ctx));
        assert_eq!(ctx.message, "没有需要清理的行尾空白");
        assert!(ctx.replaced.is_none());
    }

    #[test]
    fn markdown_helper() {
        assert!(is_markdown_path(Path::new("README.MD")));
        assert!(!is_markdown_path(Path::new("main.rs")));
    }
}
