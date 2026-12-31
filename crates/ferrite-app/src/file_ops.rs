//! Local filesystem operations used by the workspace explorer.
//!
//! Every function validates its inputs and returns a user-facing Chinese
//! message on failure so the explorer can show the problem in place (dialog
//! error label or status bar) without panicking or leaving partial copies
//! behind.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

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
    let case_only =
        cfg!(any(windows, target_os = "macos")) && current.to_lowercase() == name.to_lowercase();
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
    } else if meta.file_type().is_symlink() {
        remove_symlink(path, &meta)
    } else {
        remove_file(path)
    };
    result.map_err(|err| format!("无法删除 {}：{err}", path.display()))
}

fn remove_symlink(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    #[cfg(windows)]
    if fs::metadata(path).is_ok_and(|target| target.is_dir()) {
        // Directory symlinks and junctions must be removed with remove_dir on
        // Windows; remove_file fails on them. It only removes the link itself.
        return fs::remove_dir(path).or_else(|_| fs::remove_file(path));
    }
    let _ = meta;
    fs::remove_file(path)
}

/// Moves a local file or folder to the system recycle bin / trash.
///
/// Permanent deletion remains available through [`delete_entry`] for rollback
/// and internal cleanup paths; user-initiated explorer deletes go through this
/// function so mistakes stay recoverable like in VS Code / Notepad++.
pub(crate) fn trash_entry(path: &Path) -> Result<(), String> {
    if !path_exists(path) {
        return Err(format!("路径不存在：{}", path.display()));
    }
    // Do not canonicalize: trashing a symlink must move the link itself, not
    // its target. Only make relative paths absolute for the OS trash API.
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    platform_trash(&full).map_err(|err| format!("无法将 {} 移到回收站：{err}", path.display()))?;
    if path_exists(&full) {
        return Err(format!("移到回收站失败，原路径仍存在：{}", path.display()));
    }
    Ok(())
}

#[cfg(windows)]
fn platform_trash(path: &Path) -> Result<(), String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[repr(C)]
    struct ShFileOpStructW {
        hwnd: *mut c_void,
        w_func: u32,
        p_from: *const u16,
        p_to: *mut u16,
        f_flags: u16,
        f_any_operations_aborted: i32,
        h_name_mappings: *mut c_void,
        lpsz_progress_title: *const u16,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHFileOperationW(operation: *mut ShFileOpStructW) -> i32;
    }

    const FO_DELETE: u32 = 3;
    const FOF_SILENT: u16 = 0x0004;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_NOERRORUI: u16 = 0x0400;

    let cleaned = if path.to_string_lossy().starts_with(r"\\?\") {
        clean_resolved(path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let mut wide: Vec<u16> = cleaned.as_os_str().encode_wide().collect();
    wide.push(0);
    wide.push(0);
    let mut operation = ShFileOpStructW {
        hwnd: ptr::null_mut(),
        w_func: FO_DELETE,
        p_from: wide.as_ptr(),
        p_to: ptr::null_mut(),
        f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
        f_any_operations_aborted: 0,
        h_name_mappings: ptr::null_mut(),
        lpsz_progress_title: ptr::null(),
    };
    // SAFETY: `operation` points to a valid, NUL-terminated UTF-16 path that
    // outlives the call; all unused pointers are null as required.
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code == 0 && operation.f_any_operations_aborted == 0 {
        Ok(())
    } else {
        Err(format!("系统回收站返回错误码 {code}"))
    }
}

#[cfg(target_os = "macos")]
fn platform_trash(path: &Path) -> Result<(), String> {
    let home = std::env::var_os("HOME").ok_or_else(|| "无法确定用户目录".to_owned())?;
    let trash = PathBuf::from(home).join(".Trash");
    fs::create_dir_all(&trash).map_err(|err| err.to_string())?;
    let name = path
        .file_name()
        .ok_or_else(|| "无法确定文件名".to_owned())?;
    let mut dest = trash.join(name);
    let mut counter = 2u32;
    while path_exists(&dest) {
        let mut renamed = name.to_os_string();
        renamed.push(format!(" {counter}"));
        dest = trash.join(renamed);
        counter += 1;
    }
    fs::rename(path, &dest).map_err(|err| err.to_string())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_trash(path: &Path) -> Result<(), String> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|candidate| candidate.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .ok_or_else(|| "无法确定 XDG 数据目录".to_owned())?;
    let trash_root = data_home.join("Trash");
    let files_dir = trash_root.join("files");
    let info_dir = trash_root.join("info");
    fs::create_dir_all(&files_dir).map_err(|err| err.to_string())?;
    fs::create_dir_all(&info_dir).map_err(|err| err.to_string())?;

    let original_name = path
        .file_name()
        .ok_or_else(|| "无法确定文件名".to_owned())?
        .to_os_string();
    let mut name = original_name.clone();
    let mut dest = files_dir.join(&name);
    let mut info_path = info_dir.join(format!("{}.trashinfo", name.to_string_lossy()));
    let mut counter = 2u32;
    while path_exists(&dest) || info_path.exists() {
        name = original_name.clone();
        name.push(format!(".{counter}"));
        dest = files_dir.join(&name);
        info_path = info_dir.join(format!("{}.trashinfo", name.to_string_lossy()));
        counter += 1;
    }

    let info = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_path(path.as_os_str().as_encoded_bytes()),
        utc_timestamp()
    );
    fs::write(&info_path, info).map_err(|err| err.to_string())?;
    if let Err(err) = fs::rename(path, &dest) {
        let cross_device = err.raw_os_error() == Some(18);
        if cross_device {
            if let Err(copy_err) = copy_entry(path, &dest) {
                let _ = fs::remove_file(&info_path);
                return Err(copy_err);
            }
            if let Err(delete_err) = delete_entry(path) {
                let _ = remove_dir_tree(&dest).or_else(|_| remove_file(&dest));
                let _ = fs::remove_file(&info_path);
                return Err(delete_err);
            }
        } else {
            let _ = fs::remove_file(&info_path);
            return Err(err.to_string());
        }
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn percent_encode_path(bytes: &[u8]) -> String {
    let mut encoded = String::new();
    for byte in bytes {
        let keep =
            byte.is_ascii_alphanumeric() || matches!(*byte, b'/' | b'-' | b'_' | b'.' | b'~');
        if keep {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(all(unix, not(target_os = "macos")))]
fn utc_timestamp() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = seconds / 86_400;
    let time = seconds % 86_400;
    // Convert days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        time / 3600,
        (time % 3600) / 60,
        time % 60
    )
}

#[cfg(not(any(windows, unix)))]
fn platform_trash(_path: &Path) -> Result<(), String> {
    Err("当前平台不支持系统回收站".to_owned())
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
    if meta.file_type().is_symlink() {
        return false;
    }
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
    if meta.file_type().is_symlink() {
        return;
    }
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
    if meta.file_type().is_symlink() {
        return copy_symlink(src, dst);
    }
    if meta.is_dir() {
        if is_inside(dst, src) {
            return Err("不能把文件夹复制到它自身内部".to_owned());
        }
        copy_dir_recursive(src, dst)
    } else {
        match fs::copy(src, dst) {
            Ok(_) => Ok(()),
            Err(err) => {
                // fs::copy may have created a partial destination before
                // failing; remove it so a failed copy leaves nothing behind.
                let _ = remove_file(dst);
                Err(format!("无法复制到 {}：{err}", dst.display()))
            }
        }
    }
}

fn copy_symlink(src: &Path, dst: &Path) -> Result<(), String> {
    let target =
        fs::read_link(src).map_err(|err| format!("无法读取符号链接 {}：{err}", src.display()))?;
    #[cfg(unix)]
    let result = std::os::unix::fs::symlink(&target, dst);
    #[cfg(windows)]
    let result = {
        let target_is_dir = fs::metadata(src).map(|meta| meta.is_dir()).unwrap_or(false);
        if target_is_dir {
            std::os::windows::fs::symlink_dir(&target, dst)
        } else {
            std::os::windows::fs::symlink_file(&target, dst)
        }
    };
    result.map_err(|err| format!("无法创建符号链接 {}：{err}", dst.display()))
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
                copy_symlink(&from, &to)?;
            } else if file_type.is_dir() {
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
    if same_path(src, dst) {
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
                // Deleting the source may have removed part of it before
                // failing. Keep the complete destination copy instead of
                // deleting it, otherwise both sides would lose data.
                return Err(format!(
                    "已复制到 {}，但删除源位置失败：{delete_err}；请手动检查并清理源位置。",
                    dst.display()
                ));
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
    let path = simplify_path(path);
    let ancestor = simplify_path(ancestor);
    components_prefix(&path, &ancestor, true)
}

/// Compares two paths after resolving existing ancestors and normalizing case
/// on Windows/macOS. Used to avoid duplicate tabs and mismatched file targets
/// when the same file is reached through different casing or aliases.
pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    let left = simplify_path(left);
    let right = simplify_path(right);
    components_prefix(&left, &right, true) && components_prefix(&right, &left, true)
}

fn is_inside(path: &Path, ancestor: &Path) -> bool {
    let path = simplify_path(path);
    let ancestor = simplify_path(ancestor);
    components_prefix(&path, &ancestor, false)
}

/// Resolves a path as far as possible: existing paths are canonicalized, and
/// non-existing tails are appended to their canonicalized nearest ancestor.
fn simplify_path(path: &Path) -> PathBuf {
    if let Ok(resolved) = fs::canonicalize(path) {
        return clean_resolved(resolved);
    }
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut current = path.to_path_buf();
    while let Some(name) = current.file_name().map(|name| name.to_os_string()) {
        let Some(parent) = current.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        suffix.push(name);
        current = parent.to_path_buf();
        if let Ok(mut resolved) = fs::canonicalize(&current) {
            resolved = clean_resolved(resolved);
            for part in suffix.iter().rev() {
                resolved.push(part);
            }
            return resolved;
        }
    }
    lexical_clean(path)
}

fn lexical_clean(path: &Path) -> PathBuf {
    let mut cleaned = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !cleaned.pop() {
                    cleaned.push(component.as_os_str());
                }
            }
            _ => cleaned.push(component.as_os_str()),
        }
    }
    if cleaned.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        cleaned
    }
}

#[cfg(windows)]
fn clean_resolved(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

#[cfg(not(windows))]
fn clean_resolved(path: PathBuf) -> PathBuf {
    path
}

fn components_prefix(path: &Path, base: &Path, allow_equal: bool) -> bool {
    let mut path_components = path.components();
    for component in base.components() {
        match path_components.next() {
            Some(candidate) if components_equal(candidate, component) => {}
            _ => return false,
        }
    }
    allow_equal || path_components.next().is_some()
}

fn components_equal(left: Component<'_>, right: Component<'_>) -> bool {
    #[cfg(windows)]
    {
        left.as_os_str().to_string_lossy().to_lowercase()
            == right.as_os_str().to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        left == right
    }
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
    fn rejects_copying_folder_into_its_own_descendant() {
        let dir = temp_dir("self-copy");
        let src = create_folder(&dir, "tree").unwrap();
        fs::write(src.join("a.txt"), "data").unwrap();

        // The destination does not exist yet, so path canonicalization has to
        // resolve the existing ancestor before comparing components.
        let nested_dst = src.join("inner").join("copy");
        let err = copy_entry(&src, &nested_dst).expect_err("self copy must fail");
        assert!(err.contains("自身内部"), "unexpected error: {err}");
        assert!(!src.join("inner").exists());

        let copied = dir.join("copy");
        copy_entry(&src, &copied).unwrap();
        assert_eq!(fs::read_to_string(copied.join("a.txt")).unwrap(), "data");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn path_helpers_resolve_aliases_and_containment() {
        let dir = temp_dir("paths");
        let nested = create_folder(&dir, "parent").unwrap();
        let file = nested.join("notes.txt");
        fs::write(&file, "x").unwrap();
        let canonical_dir = fs::canonicalize(&dir).unwrap();
        let canonical_nested = canonical_dir.join("parent");
        let canonical_file = canonical_nested.join("notes.txt");

        assert!(same_path(&file, &canonical_file));
        assert!(is_within(&canonical_file, &dir));
        assert!(is_within(&canonical_file, &canonical_nested));
        assert!(is_within(&canonical_dir, &canonical_dir));
        assert!(!is_within(&dir, &canonical_nested));

        #[cfg(windows)]
        {
            let upper = PathBuf::from(canonical_file.to_string_lossy().to_uppercase());
            assert!(same_path(&file, &upper));
            assert!(is_within(&upper, &canonical_nested));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "moves a temporary file into the real Windows recycle bin"]
    fn trash_entry_moves_file_out_of_place() {
        let dir = temp_dir("trash");
        let file = dir.join("recycle-me.txt");
        fs::write(&file, "trash").unwrap();
        trash_entry(&file).unwrap();
        assert!(!file.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn copies_symbolic_links_as_links() {
        use std::os::unix::fs::symlink;
        let dir = temp_dir("symlink");
        let target = dir.join("target.txt");
        fs::write(&target, "x").unwrap();
        let link = dir.join("link.txt");
        symlink(&target, &link).unwrap();
        let copied = dir.join("copied.txt");
        copy_entry(&link, &copied).unwrap();
        assert!(fs::symlink_metadata(&copied)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_link(&copied).unwrap(), target);
        assert_eq!(fs::read_to_string(&copied).unwrap(), "x");
        // Deleting a symlink removes the link, not its target.
        delete_entry(&link).unwrap();
        assert!(target.is_file());
        assert!(!link.exists());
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
