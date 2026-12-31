//! Recursive "find in files" search and replace used by the desktop UI.
//!
//! The work runs synchronously on the UI thread for user-selected folders.
//! It bounds files by size, skips binary content and stops after a configurable
//! number of hits so a large tree cannot freeze the interface.

use std::fs;
use std::path::{Path, PathBuf};

use ferrite_core::{count_matches_in, find_all, replace_all, Document, Editor, SearchOptions};

/// Default cap on collected matches.
pub(crate) const DEFAULT_MAX_HITS: usize = 5_000;
/// Files larger than this are skipped by folder search.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Directories never descended into.
const SKIP_DIRS: &[&str] = &[".git", ".hg", ".svn", "node_modules", "target"];
/// Maximum number of per-file errors retained for the report.
const MAX_ERRORS: usize = 16;

/// One match found by [`search_folder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileHit {
    /// File containing the match.
    pub(crate) path: PathBuf,
    /// Zero-based line number.
    pub(crate) line: usize,
    /// Byte column within the line.
    pub(crate) column: usize,
    /// Byte offset of the match in the decoded document.
    pub(crate) offset: usize,
    /// Length of the match in bytes.
    pub(crate) length: usize,
    /// Trimmed preview of the containing line.
    pub(crate) preview: String,
}

/// Outcome of a folder-wide search.
#[derive(Debug, Default)]
pub(crate) struct FolderSearchReport {
    /// Matches in traversal order.
    pub(crate) hits: Vec<FileHit>,
    /// Number of text files scanned.
    pub(crate) files_scanned: usize,
    /// Number of distinct files with at least one hit.
    pub(crate) files_matched: usize,
    /// Whether the hit cap stopped the search early.
    pub(crate) truncated: bool,
    /// Human-readable errors encountered while walking the tree.
    pub(crate) errors: Vec<String>,
    /// Wall-clock duration in milliseconds.
    pub(crate) elapsed_ms: u128,
}

/// Outcome of a folder-wide replace.
#[derive(Debug, Default)]
pub(crate) struct ReplaceFilesReport {
    /// Total number of replacements applied.
    pub(crate) replaced_hits: usize,
    /// Number of files rewritten.
    pub(crate) replaced_files: usize,
    /// Files that were rewritten successfully.
    pub(crate) replaced_paths: Vec<PathBuf>,
    /// Number of text files scanned.
    pub(crate) files_scanned: usize,
    /// Whether the hit cap stopped the replace before every file was handled.
    pub(crate) truncated: bool,
    /// Human-readable errors encountered while walking or writing files.
    pub(crate) errors: Vec<String>,
    /// Wall-clock duration in milliseconds.
    pub(crate) elapsed_ms: u128,
}

/// Walks every candidate text file under `root` in deterministic order.
///
/// `visit` returns `false` to stop early. Files that are empty, oversized or
/// contain NUL bytes are skipped; read and decode failures are appended to
/// `errors`.
fn walk_text_files(
    root: &Path,
    errors: &mut Vec<String>,
    files_scanned: &mut usize,
    mut visit: impl FnMut(&Path, &[u8], &mut Vec<String>) -> bool,
) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let read = match fs::read_dir(&dir) {
            Ok(read) => read,
            Err(err) => {
                push_error(errors, format!("无法读取 {}：{err}", dir.display()));
                continue;
            }
        };
        let mut files: Vec<PathBuf> = Vec::new();
        let mut dirs: Vec<PathBuf> = Vec::new();
        for entry in read {
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                let skip = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| SKIP_DIRS.contains(&name));
                if !skip {
                    dirs.push(path);
                }
            } else if file_type.is_file() {
                files.push(path);
            }
        }
        files.sort();
        dirs.sort();
        for path in files {
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            if metadata.len() == 0 || metadata.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                push_error(errors, format!("无法读取 {}", path.display()));
                continue;
            };
            if bytes.contains(&0) {
                continue;
            }
            *files_scanned = files_scanned.saturating_add(1);
            if !visit(&path, &bytes, errors) {
                return;
            }
        }
        // Push directories in reverse so they are visited in sorted order.
        for dir in dirs.into_iter().rev() {
            stack.push(dir);
        }
    }
}

/// Searches every text file under `root` for `query`.
pub(crate) fn search_folder(
    root: &Path,
    query: &str,
    options: &SearchOptions,
    max_hits: usize,
) -> FolderSearchReport {
    let started = std::time::Instant::now();
    let mut report = FolderSearchReport::default();
    if query.is_empty() {
        report.errors.push("搜索内容为空".to_owned());
        return report;
    }
    let max_hits = max_hits.max(1);
    let mut files_scanned = 0usize;
    let mut files_matched = 0usize;
    let mut last_hit_path: Option<PathBuf> = None;
    let mut hits: Vec<FileHit> = Vec::new();
    let mut truncated = false;
    walk_text_files(
        root,
        &mut report.errors,
        &mut files_scanned,
        |path, bytes, errors| {
            let document = match Document::from_bytes(bytes) {
                Ok(document) => document,
                Err(err) => {
                    push_error(
                        errors,
                        format!("无法解码 {}：{}", path.display(), err.code()),
                    );
                    return true;
                }
            };
            let matches = match find_all(&document, query, options) {
                Ok(matches) => matches,
                Err(err) => {
                    push_error(
                        errors,
                        format!("搜索 {} 失败：{}", path.display(), err.code()),
                    );
                    return true;
                }
            };
            if matches.is_empty() {
                return true;
            }
            if last_hit_path.as_deref() != Some(path) {
                files_matched = files_matched.saturating_add(1);
                last_hit_path = Some(path.to_path_buf());
            }
            for found in matches {
                if hits.len() >= max_hits {
                    truncated = true;
                    return false;
                }
                let range = found.range();
                let (line, column) = document.line_col(range.start).unwrap_or((0, range.start));
                let preview = document
                    .read_line_text(line)
                    .map(|text| make_preview(&text, column))
                    .unwrap_or_default();
                hits.push(FileHit {
                    path: path.to_path_buf(),
                    line,
                    column,
                    offset: range.start,
                    length: range.end.saturating_sub(range.start),
                    preview,
                });
            }
            true
        },
    );
    report.hits = hits;
    report.files_scanned = files_scanned;
    report.files_matched = files_matched;
    report.truncated = truncated;
    report.elapsed_ms = started.elapsed().as_millis();
    report
}

/// Replaces every match in every text file under `root`, writing each changed
/// file back atomically while preserving its detected encoding.
///
/// The tree is scanned completely (within the hit cap) before any file is
/// touched, so exceeding `max_hits` aborts without leaving a half-applied
/// replacement behind.
pub(crate) fn replace_folder(
    root: &Path,
    query: &str,
    replacement: &str,
    options: &SearchOptions,
    max_hits: usize,
) -> ReplaceFilesReport {
    let started = std::time::Instant::now();
    let mut report = ReplaceFilesReport::default();
    if query.is_empty() {
        report.errors.push("搜索内容为空".to_owned());
        return report;
    }
    let max_hits = max_hits.max(1);
    let mut targets: Vec<PathBuf> = Vec::new();
    let mut total_hits = 0usize;
    let mut files_scanned = 0usize;
    let mut truncated = false;
    walk_text_files(
        root,
        &mut report.errors,
        &mut files_scanned,
        |path, bytes, errors| {
            let document = match Document::from_bytes(bytes) {
                Ok(document) => document,
                Err(err) => {
                    push_error(
                        errors,
                        format!("无法解码 {}：{}", path.display(), err.code()),
                    );
                    return true;
                }
            };
            let len = document.len();
            let count = match count_matches_in(&document, query, options, 0..len) {
                Ok(count) => count,
                Err(err) => {
                    push_error(
                        errors,
                        format!("搜索 {} 失败：{}", path.display(), err.code()),
                    );
                    return true;
                }
            };
            if count == 0 {
                return true;
            }
            if total_hits.saturating_add(count) > max_hits {
                truncated = true;
                return false;
            }
            total_hits = total_hits.saturating_add(count);
            targets.push(path.to_path_buf());
            true
        },
    );
    report.files_scanned = files_scanned;
    report.truncated = truncated;
    if truncated {
        // Nothing has been written yet; report the same tree-wide scan count
        // as an aborted replace.
        report.elapsed_ms = started.elapsed().as_millis();
        return report;
    }

    let mut replaced_hits = 0usize;
    let mut replaced_files = 0usize;
    let mut replaced_paths: Vec<PathBuf> = Vec::new();
    for path in targets {
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                push_error(
                    &mut report.errors,
                    format!("无法读取 {}：{err}", path.display()),
                );
                continue;
            }
        };
        let mut editor = match Document::from_bytes(&bytes).map(Editor::from_document) {
            Ok(editor) => editor,
            Err(err) => {
                push_error(
                    &mut report.errors,
                    format!("无法解码 {}：{}", path.display(), err.code()),
                );
                continue;
            }
        };
        match replace_all(&mut editor, query, replacement, options) {
            Ok(found) if found.replaced > 0 => match editor.save_as(&path) {
                Ok(()) => {
                    replaced_hits = replaced_hits.saturating_add(found.replaced);
                    replaced_files = replaced_files.saturating_add(1);
                    replaced_paths.push(path);
                }
                Err(err) => push_error(
                    &mut report.errors,
                    format!("写入 {} 失败：{}", path.display(), err.code()),
                ),
            },
            Ok(_) => {}
            Err(err) => push_error(
                &mut report.errors,
                format!("替换 {} 失败：{}", path.display(), err.code()),
            ),
        }
    }
    report.replaced_hits = replaced_hits;
    report.replaced_files = replaced_files;
    report.replaced_paths = replaced_paths;
    report.elapsed_ms = started.elapsed().as_millis();
    report
}

fn push_error(errors: &mut Vec<String>, message: String) {
    if errors.len() < MAX_ERRORS {
        errors.push(message);
    }
}

/// Builds a single-line preview around `column`, measured in bytes.
pub(crate) fn make_preview(line: &str, column: usize) -> String {
    const MAX_CHARS: usize = 120;
    let trimmed = line.trim();
    let leading_chars = line.chars().take_while(|ch| ch.is_whitespace()).count();
    let char_count = trimmed.chars().count();
    if char_count <= MAX_CHARS {
        return trimmed.to_owned();
    }
    let mut column = column.min(line.len());
    while column > 0 && !line.is_char_boundary(column) {
        column -= 1;
    }
    let anchor_chars = line
        .get(..column)
        .map(|prefix| prefix.chars().count().saturating_sub(leading_chars))
        .unwrap_or(0);
    let start_char = anchor_chars.saturating_sub(MAX_CHARS / 3);
    let start_char = start_char.min(char_count.saturating_sub(MAX_CHARS));
    let mut preview = String::from("…");
    preview.extend(trimmed.chars().skip(start_char).take(MAX_CHARS));
    preview.push('…');
    preview
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_tree(label: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ferrite-find-files-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn finds_matches_across_nested_files_with_line_and_column() {
        let root = temp_tree("nested");
        fs::create_dir_all(root.join("sub")).expect("subdir");
        fs::create_dir_all(root.join(".git")).expect("git dir");
        fs::write(root.join("a.txt"), "first needle here\nsecond line\n").expect("write");
        fs::write(root.join("sub").join("b.txt"), "no match\nNEEDLE again\n").expect("write");
        fs::write(
            root.join(".git").join("config"),
            "needle in git should be skipped",
        )
        .expect("write");

        let report = search_folder(&root, "needle", &SearchOptions::default(), 100);
        assert_eq!(report.files_scanned, 2);
        assert_eq!(report.files_matched, 2);
        assert_eq!(report.hits.len(), 2);
        let first = &report.hits[0];
        assert_eq!(first.line, 0);
        assert_eq!(first.column, 6);
        assert_eq!(first.preview, "first needle here");

        let report = search_folder(
            &root,
            "needle",
            &SearchOptions {
                case_sensitive: true,
                ..SearchOptions::default()
            },
            100,
        );
        assert_eq!(report.hits.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn respects_max_hits_and_skips_binary_files() {
        let root = temp_tree("limits");
        fs::write(root.join("many.txt"), "match match match match\n").expect("write");
        fs::write(root.join("binary.bin"), b"match\0match").expect("write");

        let report = search_folder(&root, "match", &SearchOptions::default(), 2);
        assert_eq!(report.hits.len(), 2);
        assert!(report.truncated);
        assert_eq!(report.files_scanned, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn regex_mode_and_missing_root_are_reported() {
        let root = temp_tree("regex");
        fs::write(
            root.join("code.rs"),
            "let value_1 = 10;\nlet value_2 = 20;\n",
        )
        .expect("write");
        let report = search_folder(
            &root,
            r"value_\d+",
            &SearchOptions {
                regex: true,
                ..SearchOptions::default()
            },
            10,
        );
        assert_eq!(report.hits.len(), 2);
        assert_eq!(report.hits[0].length, "value_1".len());
        let _ = fs::remove_dir_all(&root);

        let missing = search_folder(
            Path::new("definitely-missing-ferrite-folder"),
            "x",
            &SearchOptions::default(),
            10,
        );
        assert!(missing.hits.is_empty());
        assert!(!missing.errors.is_empty());
    }

    #[test]
    fn extended_mode_searches_escaped_characters() {
        let root = temp_tree("extended");
        fs::write(root.join("tabs.txt"), "a\tb\nc\td\n").expect("write");
        let options = SearchOptions {
            extended: true,
            ..SearchOptions::default()
        };
        let report = search_folder(&root, r"\t", &options, 10);
        assert_eq!(report.hits.len(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replace_folder_rewrites_matching_files_atomically() {
        let root = temp_tree("replace");
        fs::create_dir_all(root.join("sub")).expect("subdir");
        fs::write(root.join("a.txt"), "one two one\n").expect("write");
        fs::write(root.join("sub").join("b.txt"), "no match\n").expect("write");
        fs::write(root.join("sub").join("c.txt"), "one\n").expect("write");

        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let report = replace_folder(&root, "one", "1", &options, 100);
        assert_eq!(report.replaced_hits, 3);
        assert_eq!(report.replaced_files, 2);
        assert_eq!(report.files_scanned, 3);
        assert!(!report.truncated);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            fs::read_to_string(root.join("a.txt")).expect("read"),
            "1 two 1\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("sub").join("c.txt")).expect("read"),
            "1\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("sub").join("b.txt")).expect("read"),
            "no match\n"
        );
        // No temporary files are left behind.
        let leftovers: Vec<_> = fs::read_dir(&root)
            .expect("read root")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("ferrite-"))
            .collect();
        assert!(leftovers.is_empty());

        // A second pass finds nothing left to replace.
        let again = replace_folder(&root, "one", "1", &options, 100);
        assert_eq!(again.replaced_hits, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replace_folder_honours_max_hits_and_extended_escapes() {
        let root = temp_tree("replace-limits");
        fs::write(root.join("a.txt"), "x y x\n").expect("write");
        let options = SearchOptions {
            case_sensitive: true,
            extended: true,
            ..SearchOptions::default()
        };
        let report = replace_folder(&root, r"\t", r"\t", &options, 100);
        assert_eq!(report.replaced_hits, 0);
        let report = replace_folder(&root, "x", r"<\n>", &options, 100);
        assert_eq!(report.replaced_hits, 2);
        assert_eq!(
            fs::read_to_string(root.join("a.txt")).expect("read"),
            "<\n> y <\n>\n"
        );

        fs::write(root.join("big.txt"), "x x x x\n").expect("write");
        let limited = replace_folder(&root, "x", "z", &options, 2);
        assert_eq!(limited.replaced_hits, 0);
        assert!(limited.truncated);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replace_folder_cap_across_files_leaves_every_file_untouched() {
        let root = temp_tree("replace-atomic");
        fs::write(root.join("a.txt"), "x\n").expect("write");
        fs::write(root.join("b.txt"), "x\n").expect("write");
        let report = replace_folder(&root, "x", "z", &SearchOptions::default(), 1);
        assert_eq!(report.replaced_hits, 0);
        assert_eq!(report.replaced_files, 0);
        assert!(report.truncated);
        assert_eq!(fs::read_to_string(root.join("a.txt")).expect("a"), "x\n");
        assert_eq!(fs::read_to_string(root.join("b.txt")).expect("b"), "x\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn make_preview_keeps_short_lines_and_elides_long_ones() {
        assert_eq!(make_preview("  short line  ", 2), "short line");
        let long = format!("start {} end", "x".repeat(300));
        let preview = make_preview(&long, 5);
        assert!(preview.starts_with('…'));
        assert!(preview.ends_with('…'));
        assert!(preview.chars().count() <= 122);
    }
}
