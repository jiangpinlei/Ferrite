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

    /// Expands `dir` without collapsing it when it is already open.
    pub(crate) fn expand(&mut self, dir: &Path) {
        self.expanded.insert(dir.to_path_buf());
        if !self.cache.contains_key(dir) {
            self.load_dir(dir);
        }
    }

    /// Re-reads one directory without disturbing the expanded state of others.
    pub(crate) fn reload_dir(&mut self, dir: &Path) {
        self.cache.remove(dir);
        self.error = None;
        if dir.is_dir() {
            self.load_dir(dir);
        }
    }

    /// Rekeys cached listings and expanded folders after `old` was renamed or
    /// moved to `new`, then refreshes the affected parent directories.
    pub(crate) fn apply_rename(&mut self, old: &Path, new: &Path) {
        self.expanded = self
            .expanded
            .drain()
            .map(|path| replace_prefix(&path, old, new))
            .collect();
        let cached = std::mem::take(&mut self.cache);
        for (dir, mut entries) in cached {
            let new_dir = replace_prefix(&dir, old, new);
            for entry in &mut entries {
                entry.path = replace_prefix(&entry.path, old, new);
            }
            self.cache.insert(new_dir, entries);
        }
        self.error = None;
        if let Some(parent) = old.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.reload_dir(parent);
        }
        if let Some(parent) = new.parent().filter(|p| !p.as_os_str().is_empty()) {
            if Some(parent) != old.parent() {
                self.reload_dir(parent);
            }
        }
    }

    /// Drops cached listings and expanded folders below `path` after it was
    /// deleted, then refreshes its parent directory.
    pub(crate) fn apply_delete(&mut self, path: &Path) {
        self.expanded
            .retain(|candidate| !candidate.starts_with(path));
        self.cache
            .retain(|candidate, _| !candidate.starts_with(path));
        self.error = None;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.reload_dir(parent);
        }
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

    /// Expands the root and every descendant folder that can be read.
    pub(crate) fn expand_all(&mut self) {
        let Some(root) = self.folder.clone() else {
            return;
        };
        self.expanded.insert(root.clone());
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            for entry in self.entries(&dir).to_vec() {
                if entry.is_dir {
                    self.expanded.insert(entry.path.clone());
                    stack.push(entry.path);
                }
            }
        }
    }

    /// Collapses every folder below the root.
    pub(crate) fn collapse_all(&mut self) {
        self.expanded.clear();
        if let Some(root) = &self.folder {
            self.expanded.insert(root.clone());
        }
    }

    /// Returns whether a cached directory listing is empty.
    pub(crate) fn is_empty_dir(&mut self, dir: &Path) -> bool {
        self.entries(dir).is_empty()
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

/// Replaces a path prefix component-wise when `path` is `old` or below it.
fn replace_prefix(path: &Path, old: &Path, new: &Path) -> PathBuf {
    match path.strip_prefix(old) {
        Ok(rest) if rest.as_os_str().is_empty() => new.to_path_buf(),
        Ok(rest) => new.join(rest),
        Err(_) => path.to_path_buf(),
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
        let is_dir = if file_type.is_dir() {
            true
        } else if file_type.is_symlink() {
            fs::metadata(&path).is_ok_and(|meta| meta.is_dir())
        } else {
            false
        };
        entries.push(WorkspaceEntry { name, path, is_dir });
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

    #[test]
    fn rename_and_delete_rekey_cached_tree_paths() {
        let dir = temp_dir("rekey");
        let folder = dir.join("draft");
        fs::create_dir_all(folder.join("inner")).expect("nested dir");
        fs::write(folder.join("inner").join("a.txt"), "a").expect("file");
        let mut workspace = Workspace::new();
        workspace.set_folder(Some(dir.clone()));
        workspace.expand(&folder);
        workspace.expand(&folder.join("inner"));
        assert_eq!(workspace.entries(&folder.join("inner")).len(), 1);

        let renamed = dir.join("final");
        fs::rename(&folder, &renamed).expect("rename dir");
        workspace.apply_rename(&folder, &renamed);
        assert!(workspace.is_expanded(&renamed));
        assert!(workspace.is_expanded(&renamed.join("inner")));
        let inner = workspace.entries(&renamed.join("inner")).to_vec();
        assert_eq!(inner.len(), 1);
        assert_eq!(inner[0].path, renamed.join("inner").join("a.txt"));
        let root = workspace.entries(&dir).to_vec();
        assert!(root.iter().any(|entry| entry.path == renamed));

        fs::remove_dir_all(&renamed).expect("delete dir");
        workspace.apply_delete(&renamed);
        assert!(!workspace.is_expanded(&renamed.join("inner")));
        assert!(workspace.entries(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
