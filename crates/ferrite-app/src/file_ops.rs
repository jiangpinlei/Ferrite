//! Local filesystem operations used by the workspace explorer.
//!
//! Every function validates its inputs and returns a user-facing Chinese
//! message on failure so the explorer can show the problem in place (dialog
//! error label or status bar) without panicking or leaving partial copies
//! behind.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Validates a user-entered file or folder name for local and remote folders.
pub(crate) fn validate_entry_name(raw: &str) -> Result<&str, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("请输入名称".to_owned());
    }
    if name == "." || name == ".." {
        return Err("名称不能是 . 或 ..".to_owned());
    }
    if name.contains('/') || name.contains('\\') {
        return Err("名称不能包含路径分隔符".to_owned());
    }
    if name.chars().any(char::is_control) {
        return Err("名称不能包含控制字符".to_owned());
    }
    if name
        .chars()
        .any(|ch| matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err("名称不能包含 < > : \" | ? *".to_owned());
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("名称不能以点或空格结尾".to_owned());
    }
    Ok(name)
}

/// Validates and normalizes a remote directory path typed into a dialog.
pub(crate) fn normalize_remote_dir(raw: &str) -> Result<String, String> {
    let dir = raw.trim();
    if dir.is_empty() {
        return Err("请输入目标目录路径".to_owned());
    }
    if dir.chars().any(char::is_control) {
        return Err("路径不能包含控制字符".to_owned());
    }
    if dir == "/" {
        return Ok("/".to_owned());
    }
    let trimmed = dir.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("目标目录无效".to_owned());
    }
    Ok(trimmed.to_owned())
}

/// Returns whether `path` exists, including dangling symbolic links.
pub(crate) fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Returns the parent directory for menu operations, falling back to `path`.
pub(crate) fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(path)
}

/// Creates a new folder named `name` inside `dir`.
pub(crate) fn create_folder(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = validate_entry_name(name)?;
    if !dir.is_dir() {
        return Err(format!("文件夹不存在：{}", dir.display()));
    }
    let path = dir.join(name);
    match fs::create_dir(&path) {
        Ok(()) => Ok(path),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            Err(format!("已存在同名文件或文件夹：{name}"))
        }
        Err(err) => Err(format!("无法创建文件夹：{err}")),
    }
}

/// Renames a file or folder in place, returning its new path.
pub(crate) fn rename_entry(path: &Path, raw_name: &str) -> Result<PathBuf, String> {
    let name = validate_entry_name(raw_name)?;
    let Some(current) = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
    else {
        return Err("无法重命名该路径".to_owned());
    };
    if current == name {
        return Ok(path.to_path_buf());
    }
    if !path_exists(path) {
        return Err(format!("文件或文件夹不存在：{}", path.display()));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| "无法重命名根目录".to_owned())?;
    let dest = parent.join(name);
    let case_only = cfg!(windows) && current.to_lowercase() == name.to_lowercase();
    if !case_only && path_exists(&dest) {
        return Err(format!("已存在同名文件或文件夹：{name}"));
    }
    fs::rename(path, &dest).map_err(|err| format!("无法重命名：{err}"))?;
    Ok(dest)
}

/// Permanently deletes a file, symbolic link or folder tree.
pub(crate) fn delete_entry(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => format!("文件或文件夹不存在：{}", path.display()),
        _ => format!("无法访问 {}：{err}", path.display()),
    })?;
    let result = if meta.is_dir() {
        remove_dir_tree(path)
    } else {
        remove_file(path)
    };
    result.map_err(|err| format!("无法删除 {}：{err}", path.display()))
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(first) => {
            if clear_readonly_file(path) {
                fs::remove_file(path)
            } else {
                Err(first)
            }
        }
    }
}

fn remove_dir_tree(path: &Path) -> io::Result<()> {
    let first = match fs::remove_dir_all(path) {
        Ok(()) => return Ok(()),
        Err(err) => err,
    };
    if !path_exists(path) {
        return Ok(());
    }
    clear_readonly_recursive(path);
    fs::remove_dir_all(path).map_err(|_| first)
}

#[allow(clippy::permissions_set_readonly_false)] // only used on Windows; Unix clears the owner-write bit explicitly
fn clear_readonly_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let mut permissions = meta.permissions();
    if !permissions.readonly() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(permissions.mode() | 0o200);
    }
    #[cfg(not(unix))]
    {
        permissions.set_readonly(false);
    }
    fs::set_permissions(path, permissions).is_ok()
}

fn clear_readonly_recursive(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_dir() {
        let _ = clear_readonly_file(path);
        return;
    }
    let _ = clear_readonly_file(path);
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            clear_readonly_recursive(&entry.path());
        }
    }
}

/// Copies a file or folder tree to `dst`, which must not exist yet.
pub(crate) fn copy_entry(src: &Path, dst: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(src).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => format!("文件或文件夹不存在：{}", src.display()),
        _ => format!("无法访问 {}：{err}", src.display()),
    })?;
    if path_exists(dst) {
        return Err(format!("目标位置已存在同名项：{}", dst.display()));
    }
    if meta.is_dir() {
        if is_inside(dst, src) {
            return Err("不能把文件夹复制到它自身内部".to_owned());
        }
        copy_dir_recursive(src, dst)
    } else {
        fs::copy(src, dst)
            .map(|_| ())
            .map_err(|err| format!("无法复制到 {}：{err}", dst.display()))
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir(dst).map_err(|err| format!("无法创建文件夹 {}：{err}", dst.display()))?;
    let result = (|| -> Result<(), String> {
        let entries =
            fs::read_dir(src).map_err(|err| format!("无法读取 {}：{err}", src.display()))?;
        for entry in entries {
            let entry = entry.map_err(|err| format!("无法读取 {}：{err}", src.display()))?;
            let file_type = entry
                .file_type()
                .map_err(|err| format!("无法访问 {}：{err}", entry.path().display()))?;
            let from = entry.path();
            let to = dst.join(entry.file_name());
            if file_type.is_symlink() {
                return Err(format!("暂不支持复制符号链接：{}", from.display()));
            }
            if file_type.is_dir() {
                copy_dir_recursive(&from, &to)?;
            } else {
                fs::copy(&from, &to)
                    .map(|_| ())
                    .map_err(|err| format!("无法复制到 {}：{err}", to.display()))?;
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = remove_dir_tree(dst);
    }
    result
}

/// Moves a file or folder tree to `dst`, which must not exist yet.
///
/// Falls back to copy-and-delete when the rename crosses filesystem
/// boundaries.
pub(crate) fn move_entry(src: &Path, dst: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(src).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => format!("文件或文件夹不存在：{}", src.display()),
        _ => format!("无法访问 {}：{err}", src.display()),
    })?;
    if src == dst {
        return Err("源路径与目标路径相同".to_owned());
    }
    if path_exists(dst) {
        return Err(format!("目标位置已存在同名项：{}", dst.display()));
    }
    if meta.is_dir() && is_inside(dst, src) {
        return Err("不能把文件夹移动到它自身内部".to_owned());
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(err) => {
            if !is_cross_device(&err) {
                return Err(format!("无法移动到 {}：{err}", dst.display()));
            }
            copy_entry(src, dst)?;
            if let Err(delete_err) = delete_entry(src) {
                let _ = delete_entry(dst);
                return Err(format!("已复制到目标位置，但删除源失败：{delete_err}"));
            }
            Ok(())
        }
    }
}

fn is_cross_device(err: &io::Error) -> bool {
    #[cfg(windows)]
    {
        // ERROR_NOT_SAME_DEVICE
        err.raw_os_error() == Some(17)
    }
    #[cfg(not(windows))]
    {
        // EXDEV
        err.raw_os_error() == Some(18)
    }
}

/// Returns a non-existing destination for copying `src` into `dir`,
/// appending " (2)", " (3)"… when a name is already taken.
pub(crate) fn copy_destination(dir: &Path, src: &Path) -> PathBuf {
    let name = src
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "未命名".to_owned());
    let first = dir.join(&name);
    if !path_exists(&first) {
        return first;
    }
    let is_dir = fs::symlink_metadata(src)
        .map(|meta| meta.is_dir())
        .unwrap_or(false);
    let (stem, extension) = split_name(&name, is_dir);
    for number in 2u32.. {
        let candidate = dir.join(format!("{stem} ({number}){extension}"));
        if !path_exists(&candidate) {
            return candidate;
        }
    }
    unreachable!("u32 copy counter cannot be exhausted in practice")
}

fn split_name(name: &str, is_dir: bool) -> (String, String) {
    if is_dir {
        return (name.to_owned(), String::new());
    }
    match name.rfind('.') {
        Some(index) if index > 0 => (name[..index].to_owned(), name[index..].to_owned()),
        _ => (name.to_owned(), String::new()),
    }
}

/// Returns whether `path` is `ancestor` itself or lies inside it.
pub(crate) fn is_within(path: &Path, ancestor: &Path) -> bool {
    path == ancestor || path.starts_with(ancestor)
}

fn is_inside(path: &Path, ancestor: &Path) -> bool {
    let normalize = |value: &Path| fs::canonicalize(value).unwrap_or_else(|_| value.to_path_buf());
    let path = normalize(path);
    let ancestor = normalize(ancestor);
    starts_with_components(&path, &ancestor)
}

fn starts_with_components(path: &Path, base: &Path) -> bool {
    let mut path_components = path.components();
    for component in base.components() {
        match path_components.next() {
            Some(candidate) if candidate == component => {}
            _ => return false,
        }
    }
    path_components.next().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ferrite-file-ops-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn validates_entry_names_like_explorer_dialogs() {
        assert_eq!(validate_entry_name(" notes.txt ").unwrap(), "notes.txt");
        assert!(validate_entry_name("").is_err());
        assert!(validate_entry_name("..").is_err());
        assert!(validate_entry_name("a/b").is_err());
        assert!(validate_entry_name("bad:name").is_err());
        assert!(validate_entry_name("trailing.").is_err());
    }

    #[test]
    fn creates_renames_and_deletes_folders_recursively() {
        let dir = temp_dir("folder");
        let folder = create_folder(&dir, "draft").unwrap();
        assert!(folder.is_dir());
        assert!(create_folder(&dir, "draft").is_err());

        let nested = create_folder(&folder, "inner").unwrap();
        fs::write(nested.join("a.txt"), "hello").unwrap();
        fs::write(folder.join("b.txt"), "world").unwrap();

        let renamed = rename_entry(&folder, "final").unwrap();
        assert_eq!(renamed, dir.join("final"));
        assert!(!folder.exists());
        assert!(renamed.join("inner").join("a.txt").is_file());
        assert!(rename_entry(&renamed, "final").unwrap() == renamed);

        delete_entry(&renamed).unwrap();
        assert!(!renamed.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_uses_unique_names_and_move_rejects_inside_targets() {
        let dir = temp_dir("copy");
        let origin = create_folder(&dir, "origin").unwrap();
        let src_dir = create_folder(&origin, "src").unwrap();
        fs::write(src_dir.join("notes.txt"), "one").unwrap();

        let first = copy_destination(&dir, &src_dir);
        assert_eq!(first, dir.join("src"));
        copy_entry(&src_dir, &first).unwrap();
        let second = copy_destination(&dir, &src_dir);
        assert_eq!(second, dir.join("src (2)"));
        copy_entry(&src_dir, &second).unwrap();
        assert_eq!(fs::read_to_string(second.join("notes.txt")).unwrap(), "one");

        let file_src = dir.join("notes.md");
        fs::write(&file_src, "md").unwrap();
        let file_copy = dir.join("notes.md");
        let unique = copy_destination(&dir, &file_src);
        assert_eq!(unique.file_name().unwrap(), "notes (2).md");
        let _ = file_copy;

        let moved_into_self = move_entry(&src_dir, &src_dir.join("inner"));
        assert!(moved_into_self.is_err());

        let moved_to = dir.join("moved.md");
        move_entry(&file_src, &moved_to).unwrap();
        assert!(!file_src.exists());
        assert_eq!(fs::read_to_string(&moved_to).unwrap(), "md");

        assert!(move_entry(&dir.join("src"), &second).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_remote_directory_input() {
        assert_eq!(normalize_remote_dir(" /opt/app/ ").unwrap(), "/opt/app");
        assert_eq!(normalize_remote_dir("/").unwrap(), "/");
        assert!(normalize_remote_dir("   ").is_err());
        assert!(normalize_remote_dir("/tmp/a\nb").is_err());
    }
}
