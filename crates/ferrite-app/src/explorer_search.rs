//! Explorer filename/content search, including cancellable background work.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use ferrite_core::SearchOptions;

use crate::find_files::search_folder;

/// Maximum number of explorer results retained.
pub(crate) const MAX_RESULTS: usize = 1_000;
/// Maximum content-search hits requested from the folder scanner.
const MAX_CONTENT_HITS: usize = 4_000;

/// Search scope in the explorer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ExplorerSearchMode {
    /// Match file and folder names.
    #[default]
    Name,
    /// Match text inside files.
    Content,
}

/// One explorer result row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExplorerSearchResult {
    /// File or folder path.
    pub(crate) path: PathBuf,
    /// Matching text line, when this is a content result.
    pub(crate) line: Option<usize>,
    /// Byte range to select when opening a content result.
    pub(crate) range: Option<std::ops::Range<usize>>,
    /// Trimmed text preview.
    pub(crate) preview: String,
}

/// Completed search response.
#[derive(Debug, Clone)]
pub(crate) struct ExplorerSearchReport {
    /// Search request identifier, used to discard stale results.
    pub(crate) request: u64,
    /// Results in deterministic path order.
    pub(crate) results: Vec<ExplorerSearchResult>,
    /// Human-readable summary.
    pub(crate) status: String,
}

/// Explorer search state and its background worker.
#[derive(Debug, Default)]
pub(crate) struct ExplorerSearchState {
    /// Current query.
    pub(crate) query: String,
    /// Name or content matching.
    pub(crate) mode: ExplorerSearchMode,
    /// Case-sensitive matching.
    pub(crate) case_sensitive: bool,
    /// Whole-word matching for content.
    pub(crate) whole_word: bool,
    /// Latest completed report.
    pub(crate) report: Option<ExplorerSearchReport>,
    /// File groups collapsed by the user in content-search results.
    pub(crate) collapsed_files: HashSet<PathBuf>,
    /// Debounce deadline for an edited query.
    pub(crate) due: Option<Instant>,
    /// Signature of the query/options last submitted.
    submitted: String,
    /// Receiver for the active background search.
    receiver: Option<Receiver<ExplorerSearchReport>>,
    /// Monotonically increasing request identifier.
    request: u64,
}

impl ExplorerSearchState {
    /// Cancels any active search and resets all results.
    pub(crate) fn reset(&mut self) {
        self.receiver = None;
        self.report = None;
        self.collapsed_files.clear();
        self.due = None;
        self.submitted.clear();
        self.request = self.request.wrapping_add(1);
    }

    /// Marks the current query for a debounced search.
    pub(crate) fn schedule(&mut self) {
        self.due = Some(Instant::now() + Duration::from_millis(280));
    }

    /// Returns whether the query/options changed since the last submission.
    pub(crate) fn needs_search(&self) -> bool {
        self.signature() != self.submitted
    }

    /// Starts a name search immediately or a content search on a worker thread.
    pub(crate) fn start(&mut self, root: &Path) {
        self.reset();
        self.submitted = self.signature();
        let query = self.query.trim().to_owned();
        if query.is_empty() || !root.is_dir() {
            return;
        }
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        if self.mode == ExplorerSearchMode::Name {
            let mut results = search_names(root, &query, self.case_sensitive);
            results.truncate(MAX_RESULTS);
            let files_matched = results.len();
            let status = format!("找到 {files_matched} 个名称匹配");
            self.report = Some(ExplorerSearchReport {
                request,
                results,
                status,
            });
            return;
        }
        let root = root.to_path_buf();
        let options = SearchOptions {
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            ..SearchOptions::default()
        };
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        std::thread::spawn(move || {
            let report = search_folder(&root, &query, &options, MAX_CONTENT_HITS);
            let files_matched = report.files_matched;
            let files_scanned = report.files_scanned;
            let hit_count = report.hits.len();
            let mut results: Vec<ExplorerSearchResult> = report
                .hits
                .into_iter()
                .take(MAX_RESULTS)
                .map(|hit| ExplorerSearchResult {
                    path: hit.path,
                    line: Some(hit.line),
                    range: Some(hit.offset..hit.offset + hit.length),
                    preview: hit.preview,
                })
                .collect();
            results.sort_by(|left, right| {
                left.path
                    .cmp(&right.path)
                    .then_with(|| left.line.cmp(&right.line))
            });
            let truncated = report.truncated || hit_count >= MAX_RESULTS;
            let elapsed_ms = report.elapsed_ms;
            let status = format!(
                "{files_matched} 个文件 · {files_scanned} 个已扫描 · {hit_count} 处匹配{} · {elapsed_ms} ms",
                if truncated { "（已达上限）" } else { "" }
            );
            let _ = sender.send(ExplorerSearchReport {
                request,
                results,
                status,
            });
        });
    }

    /// Receives a finished background report, discarding stale requests.
    pub(crate) fn poll(&mut self) -> bool {
        let Some(receiver) = self.receiver.as_ref() else {
            return false;
        };
        match receiver.try_recv() {
            Ok(report) if report.request == self.request => {
                self.receiver = None;
                self.report = Some(report);
                true
            }
            Ok(_) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.receiver = None;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
        }
    }

    /// Whether content search is currently running.
    pub(crate) fn is_running(&self) -> bool {
        self.receiver.is_some()
    }

    fn signature(&self) -> String {
        format!(
            "{:?}|{}|{}|{}",
            self.mode, self.query, self.case_sensitive, self.whole_word
        )
    }
}

/// Searches folder and file names, including folders needed to reach matches.
fn search_names(root: &Path, query: &str, case_sensitive: bool) -> Vec<ExplorerSearchResult> {
    let needle = if case_sensitive {
        query.to_owned()
    } else {
        query.to_lowercase()
    };
    let mut matched_paths = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = read
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .collect();
        children.sort();
        for path in children {
            let Ok(file_type) = fs::symlink_metadata(&path).map(|meta| meta.file_type()) else {
                continue;
            };
            if file_type.is_dir()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| {
                        matches!(name, ".git" | ".hg" | ".svn" | "node_modules" | "target")
                    })
            {
                continue;
            }
            if !file_type.is_dir() && !file_type.is_file() {
                continue;
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let haystack = if case_sensitive {
                name.to_string()
            } else {
                name.to_lowercase()
            };
            if haystack.contains(&needle) {
                matched_paths.push(path.clone());
            }
            if file_type.is_dir() {
                stack.push(path);
            }
        }
    }
    matched_paths.sort();
    matched_paths.truncate(MAX_RESULTS);
    matched_paths
        .into_iter()
        .map(|path| ExplorerSearchResult {
            path,
            line: None,
            range: None,
            preview: String::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ferrite-explorer-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn name_search_recurses_and_honors_case() {
        let dir = temp_dir("names");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/Main.rs"), "fn main() {}").unwrap();
        fs::write(dir.join("notes.txt"), "hello").unwrap();
        let insensitive = search_names(&dir, "MAIN", false);
        assert_eq!(insensitive.len(), 1);
        assert!(insensitive[0].path.ends_with("Main.rs"));
        assert!(search_names(&dir, "MAIN", true).is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn background_content_search_finds_line_and_range() {
        let dir = temp_dir("content");
        fs::write(dir.join("a.txt"), "first\nneedle here\nlast").unwrap();
        let mut state = ExplorerSearchState {
            query: "needle".into(),
            mode: ExplorerSearchMode::Content,
            ..ExplorerSearchState::default()
        };
        state.start(&dir);
        let deadline = Instant::now() + Duration::from_secs(5);
        while state.report.is_none() && Instant::now() < deadline {
            state.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        let report = state.report.expect("search report");
        assert!(report.status.contains("1 个文件"));
        assert_eq!(report.results.len(), 1);
        assert_eq!(report.results[0].line, Some(1));
        assert!(report.results[0].range.is_some());
        let _ = fs::remove_dir_all(dir);
    }
}
