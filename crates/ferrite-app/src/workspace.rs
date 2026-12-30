//! Folder tree state for the "文件夹" workspace side panel.
//!
//! Directory listings are read lazily the first time a folder is expanded and
//! cached until the user refreshes or chooses another root.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// One entry in a directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkspaceEntry {
    /// File or directory name shown in the tree.
    pub(crate) name: String,
    /// Full path used to open files and expand folders.
    pub(crate) path: PathBuf,
    /// Whether the entry is a directory.
    pub(crate) is_dir: bool,
}

/// Cached tree state for a root folder.
#[derive(Debug, Default)]
pub(crate) struct Workspace {
    folder: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    cache: HashMap<PathBuf, Vec<WorkspaceEntry>>,
    error: Option<String>,
}

impl Workspace {
    /// Creates an empty workspace.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Returns the root folder, if one is open.
    pub(crate) fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// Returns the last listing error, if any.
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Opens `folder` as the new root, clearing cached listings.
    pub(crate) fn set_folder(&mut self, folder: Option<PathBuf>) {
        self.expanded.clear();
        self.cache.clear();
        self.error = None;
        self.folder = folder;
        if let Some(root) = self.folder.clone() {
            self.expanded.insert(root.clone());
            self.load_dir(&root);
        }
    }

    /// Loads `dir` if needed and returns its entries.
    pub(crate) fn entries(&mut self, dir: &Path) -> &[WorkspaceEntry] {
        if !self.cache.contains_key(dir) {
            self.load_dir(dir);
        }
        self.cache.get(dir).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Returns whether `dir` is currently expanded.
    pub(crate) fn is_expanded(&self, dir: &Path) -> bool {
        self.expanded.contains(dir)
    }

    /// Expands or collapses `dir`, loading its entries when expanding.
    pub(crate) fn toggle(&mut self, dir: &Path) {
        if self.expanded.remove(dir) {
            return;
        }
        self.expanded.insert(dir.to_path_buf());
        self.load_dir(dir);
    }

    /// Drops cached listings and collapses all folders, keeping the root.
    pub(crate) fn refresh(&mut self) {
        self.cache.clear();
        self.error = None;
        let root = self.folder.clone();
        if let Some(root) = root {
            self.expanded.clear();
            self.expanded.insert(root.clone());
            self.load_dir(&root);
        }
    }

    fn load_dir(&mut self, dir: &Path) {
        match read_entries(dir) {
            Ok(entries) => {
                self.cache.insert(dir.to_path_buf(), entries);
            }
            Err(err) => {
                self.cache.insert(dir.to_path_buf(), Vec::new());
                self.error = Some(format!("无法读取 {}：{err}", dir.display()));
            }
        }
    }
}

/// Reads and deterministically sorts one directory: folders first, then names
/// in case-insensitive order.
fn read_entries(dir: &Path) -> io::Result<Vec<WorkspaceEntry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        entries.push(WorkspaceEntry {
            name,
            path,
            is_dir: file_type.is_dir(),
        });
    }
    entries.sort_by(|left, right| {
        right
            .is_dir
            .cmp(&left.is_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ferrite-workspace-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn lists_folders_before_files_in_case_insensitive_order() {
        let dir = temp_dir("sort");
        fs::create_dir_all(dir.join("zeta")).expect("dir");
        fs::create_dir_all(dir.join("Alpha")).expect("dir");
        fs::write(dir.join("beta.txt"), "b").expect("file");
        fs::write(dir.join("alpha.txt"), "a").expect("file");

        let entries = read_entries(&dir).expect("read");
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "zeta", "alpha.txt", "beta.txt"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn toggle_loads_and_collapses_folders() {
        let dir = temp_dir("toggle");
        fs::create_dir_all(dir.join("sub")).expect("subdir");
        fs::write(dir.join("sub").join("nested.txt"), "nested").expect("file");

        let mut workspace = Workspace::new();
        workspace.set_folder(Some(dir.clone()));
        assert!(workspace.is_expanded(&dir));
        let root_entries: Vec<WorkspaceEntry> = workspace.entries(&dir).to_vec();
        assert_eq!(root_entries.len(), 1);
        assert!(root_entries[0].is_dir);

        let sub = dir.join("sub");
        workspace.toggle(&sub);
        assert!(workspace.is_expanded(&sub));
        let nested: Vec<WorkspaceEntry> = workspace.entries(&sub).to_vec();
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].name, "nested.txt");

        workspace.toggle(&sub);
        assert!(!workspace.is_expanded(&sub));
        assert!(workspace.is_expanded(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refresh_picks_up_new_files_and_missing_root_reports_error() {
        let dir = temp_dir("refresh");
        fs::write(dir.join("first.txt"), "1").expect("file");
        let mut workspace = Workspace::new();
        workspace.set_folder(Some(dir.clone()));
        assert_eq!(workspace.entries(&dir).len(), 1);

        fs::write(dir.join("second.txt"), "2").expect("file");
        workspace.refresh();
        assert_eq!(workspace.entries(&dir).len(), 2);

        workspace.set_folder(Some(dir.join("missing")));
        let _ = workspace.entries(&dir.join("missing"));
        assert!(workspace.error().is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
