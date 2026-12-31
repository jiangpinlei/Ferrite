//! Windows file-association registration, repair and cleanup.
//!
//! Everything is written under `HKCU\Software\Classes` and
//! `HKCU\Software\Ferrite`, so no administrator rights are required.
//!
//! Registry access goes through `advapi32` directly instead of spawning
//! `reg.exe`: the GUI executable has no console, and launching dozens of
//! console processes made Windows flash cmd windows during association repair.

#[cfg(windows)]
use std::ffi::c_void;

/// ProgID used for all text files that Ferrite claims.
pub(crate) const PROG_ID: &str = "Ferrite.TextFile";

/// Common text/code extensions registered for Ferrite.
pub(crate) const ASSOCIATED_EXTENSIONS: &[&str] = &[
    ".txt",
    ".md",
    ".markdown",
    ".log",
    ".ini",
    ".cfg",
    ".conf",
    ".json",
    ".yaml",
    ".yml",
    ".toml",
    ".xml",
    ".csv",
    ".rst",
    ".tex",
    ".c",
    ".h",
    ".cpp",
    ".hpp",
    ".py",
    ".js",
    ".ts",
    ".css",
    ".html",
    ".sh",
    ".bat",
    ".cmd",
    ".ps1",
    ".sql",
    ".rs",
    ".go",
    ".java",
];

#[cfg(windows)]
mod winreg_ffi {
    use super::c_void;

    pub(super) type Hkey = *mut c_void;
    pub(super) const HKEY_CURRENT_USER: Hkey = 0x8000_0001usize as Hkey;
    pub(super) const KEY_QUERY_VALUE: u32 = 0x0001;
    pub(super) const KEY_SET_VALUE: u32 = 0x0002;
    pub(super) const KEY_CREATE_SUB_KEY: u32 = 0x0004;
    pub(super) const REG_SZ: u32 = 1;
    pub(super) const ERROR_SUCCESS: i32 = 0;

    #[link(name = "advapi32")]
    extern "system" {
        pub(super) fn RegCreateKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            reserved: u32,
            class: *mut u16,
            options: u32,
            sam: u32,
            security_attributes: *const c_void,
            result: *mut Hkey,
            disposition: *mut u32,
        ) -> i32;
        pub(super) fn RegOpenKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            options: u32,
            sam: u32,
            result: *mut Hkey,
        ) -> i32;
        pub(super) fn RegSetValueExW(
            hkey: Hkey,
            value_name: *const u16,
            reserved: u32,
            value_type: u32,
            data: *const u8,
            data_len: u32,
        ) -> i32;
        pub(super) fn RegQueryValueExW(
            hkey: Hkey,
            value_name: *const u16,
            reserved: *mut u32,
            value_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        pub(super) fn RegDeleteValueW(hkey: Hkey, value_name: *const u16) -> i32;
        pub(super) fn RegDeleteTreeW(hkey: Hkey, sub_key: *const u16) -> i32;
        pub(super) fn RegCloseKey(hkey: Hkey) -> i32;
    }
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Writes a REG_SZ value under HKCU, creating the key (and parents) if needed.
/// `value_name` of `None` writes the key's default value.
#[cfg(windows)]
fn reg_add(sub_key: &str, value_name: Option<&str>, data: &str) -> Result<(), String> {
    use winreg_ffi::*;

    let key_wide = wide(sub_key);
    let name_wide = wide(value_name.unwrap_or(""));
    let data_bytes: Vec<u8> = data
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    let data_len =
        u32::try_from(data_bytes.len()).map_err(|_| format!("注册表值过长：HKCU\\{sub_key}"))?;

    // SAFETY: all pointers reference live, NUL-terminated UTF-16 buffers or
    // out-parameters on this stack frame for the duration of each call.
    unsafe {
        let mut handle: Hkey = std::ptr::null_mut();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key_wide.as_ptr(),
            0,
            std::ptr::null_mut(),
            0,
            KEY_QUERY_VALUE | KEY_SET_VALUE | KEY_CREATE_SUB_KEY,
            std::ptr::null(),
            &mut handle,
            std::ptr::null_mut(),
        );
        if status != ERROR_SUCCESS {
            return Err(format!(
                "写入注册表失败：HKCU\\{sub_key}（错误码 {status}）"
            ));
        }
        let status = RegSetValueExW(
            handle,
            name_wide.as_ptr(),
            0,
            REG_SZ,
            data_bytes.as_ptr(),
            data_len,
        );
        RegCloseKey(handle);
        if status != ERROR_SUCCESS {
            return Err(format!(
                "写入注册表值失败：HKCU\\{sub_key}（错误码 {status}）"
            ));
        }
        Ok(())
    }
}

/// Creates an empty key under HKCU.
#[cfg(windows)]
fn reg_add_key(sub_key: &str) -> Result<(), String> {
    use winreg_ffi::*;

    let key_wide = wide(sub_key);
    // SAFETY: `key_wide` is a live NUL-terminated UTF-16 string and the
    // returned handle is closed before returning.
    unsafe {
        let mut handle: Hkey = std::ptr::null_mut();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key_wide.as_ptr(),
            0,
            std::ptr::null_mut(),
            0,
            KEY_CREATE_SUB_KEY,
            std::ptr::null(),
            &mut handle,
            std::ptr::null_mut(),
        );
        if status != ERROR_SUCCESS {
            return Err(format!(
                "创建注册表项失败：HKCU\\{sub_key}（错误码 {status}）"
            ));
        }
        RegCloseKey(handle);
        Ok(())
    }
}

/// Deletes a key and all of its subkeys/values. Missing keys are ignored.
#[cfg(windows)]
fn reg_delete_key(sub_key: &str) {
    use winreg_ffi::*;

    let key_wide = wide(sub_key);
    // SAFETY: `key_wide` is NUL-terminated and remains alive for the call;
    // deleting a missing key is harmless and its status is ignored.
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, key_wide.as_ptr());
    }
}

/// Deletes a single value (or the default value when `value_name` is `None`).
#[cfg(windows)]
fn reg_delete_value(sub_key: &str, value_name: Option<&str>) {
    use winreg_ffi::*;

    let key_wide = wide(sub_key);
    let name_wide = wide(value_name.unwrap_or(""));
    // SAFETY: both buffers are live NUL-terminated UTF-16 strings; failures
    // (for example a missing key/value) are intentionally ignored.
    unsafe {
        let mut handle: Hkey = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key_wide.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut handle,
        ) == ERROR_SUCCESS
        {
            RegDeleteValueW(handle, name_wide.as_ptr());
            RegCloseKey(handle);
        }
    }
}

/// Reads the default REG_SZ value of a key under HKCU.
#[cfg(windows)]
fn reg_query_default(sub_key: &str) -> Option<String> {
    use winreg_ffi::*;

    let key_wide = wide(sub_key);
    let empty_name = wide("");
    // SAFETY: buffers are valid for each call; the second call fills a buffer
    // sized from the length reported by the first call.
    unsafe {
        let mut handle: Hkey = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key_wide.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut handle,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let mut value_type: u32 = 0;
        let mut byte_len: u32 = 0;
        let status = RegQueryValueExW(
            handle,
            empty_name.as_ptr(),
            std::ptr::null_mut(),
            &mut value_type,
            std::ptr::null_mut(),
            &mut byte_len,
        );
        if status != ERROR_SUCCESS || byte_len == 0 {
            RegCloseKey(handle);
            return None;
        }
        let mut buffer = vec![0u8; byte_len as usize + 2];
        let mut actual_len = buffer.len() as u32;
        let status = RegQueryValueExW(
            handle,
            empty_name.as_ptr(),
            std::ptr::null_mut(),
            &mut value_type,
            buffer.as_mut_ptr(),
            &mut actual_len,
        );
        RegCloseKey(handle);
        if status != ERROR_SUCCESS && status != 234 {
            return None;
        }
        let units: Vec<u16> = buffer
            .chunks_exact(2)
            .take((actual_len as usize).min(buffer.len()) / 2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        let len = units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units.len());
        Some(String::from_utf16_lossy(&units[..len]))
    }
}

#[cfg(windows)]
fn notify_shell() {
    extern "system" {
        fn SHChangeNotify(event_id: i32, flags: u32, item1: *const c_void, item2: *const c_void);
    }
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    // SAFETY: null item pointers are valid for SHCNF_IDLIST with
    // SHCNE_ASSOCCHANGED; the call only asks Explorer to reload associations.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, 0, std::ptr::null(), std::ptr::null());
    }
}

/// Writes Ferrite's ProgID, Open With entries, capabilities and default
/// handler values for common text extensions under HKCU.
pub(crate) fn register_file_associations() -> Result<(), String> {
    #[cfg(not(windows))]
    {
        Err("文件关联注册目前仅支持 Windows".to_owned())
    }
    #[cfg(windows)]
    {
        let exe =
            std::env::current_exe().map_err(|err| format!("无法确定 Ferrite 程序路径：{err}"))?;
        let exe_text = exe.to_string_lossy();
        let open_command = format!("\"{exe_text}\" \"%1\"");
        let icon = format!("\"{exe_text}\",0");

        reg_add(
            r"Software\Classes\Ferrite.TextFile",
            None,
            "Ferrite 文本文件",
        )?;
        reg_add(
            r"Software\Classes\Ferrite.TextFile\DefaultIcon",
            None,
            &icon,
        )?;
        reg_add(
            r"Software\Classes\Ferrite.TextFile\shell\open\command",
            None,
            &open_command,
        )?;

        reg_add(
            r"Software\Classes\Applications\ferrite.exe",
            None,
            "Ferrite",
        )?;
        // Explorer's "Open with" list reads FriendlyAppName for entries under
        // Applications\<exe>; without it Windows falls back to the file name
        // `ferrite.exe` even though the key's default value is "Ferrite".
        reg_add(
            r"Software\Classes\Applications\ferrite.exe",
            Some("FriendlyAppName"),
            "Ferrite",
        )?;
        reg_add(
            r"Software\Classes\Applications\ferrite.exe\DefaultIcon",
            None,
            &icon,
        )?;
        reg_add(
            r"Software\Classes\Applications\ferrite.exe\shell\open\command",
            None,
            &open_command,
        )?;

        // Explorer context menu: "Open with Ferrite".
        reg_add(r"Software\Classes\*\shell\Ferrite", None, "用 Ferrite 打开")?;
        reg_add(r"Software\Classes\*\shell\Ferrite", Some("Icon"), &icon)?;
        reg_add(
            r"Software\Classes\*\shell\Ferrite\command",
            None,
            &open_command,
        )?;

        reg_add(
            r"Software\Ferrite\Capabilities",
            Some("ApplicationName"),
            "Ferrite",
        )?;
        reg_add(
            r"Software\Ferrite\Capabilities",
            Some("ApplicationDescription"),
            "Ferrite 现代文本编辑器",
        )?;
        reg_add(
            r"Software\Ferrite\Capabilities",
            Some("ApplicationIcon"),
            &icon,
        )?;

        for extension in ASSOCIATED_EXTENSIONS {
            let ext_key = format!(r"Software\Classes\{extension}");
            reg_add(&ext_key, None, PROG_ID)?;
            reg_add(&format!(r"{ext_key}\OpenWithProgids"), Some(PROG_ID), "")?;
            reg_add_key(&format!(
                r"Software\Classes\Applications\ferrite.exe\SupportedTypes\{extension}"
            ))?;
            reg_add(
                r"Software\Ferrite\Capabilities\FileAssociations",
                Some(extension),
                PROG_ID,
            )?;
        }
        reg_add(
            r"Software\RegisteredApplications",
            Some("Ferrite"),
            r"Software\Ferrite\Capabilities",
        )?;
        notify_shell();
        Ok(())
    }
}

/// Removes only Ferrite-owned registry entries. Extension default values are
/// deleted only when they still point at Ferrite's ProgID.
pub(crate) fn unregister_file_associations() -> Result<(), String> {
    #[cfg(not(windows))]
    {
        Err("文件关联清理目前仅支持 Windows".to_owned())
    }
    #[cfg(windows)]
    {
        reg_delete_value(r"Software\RegisteredApplications", Some("Ferrite"));
        reg_delete_key(r"Software\Ferrite");
        reg_delete_key(r"Software\Classes\Applications\ferrite.exe");
        reg_delete_key(r"Software\Classes\*\shell\Ferrite");
        reg_delete_key(r"Software\Classes\Ferrite.TextFile");
        for extension in ASSOCIATED_EXTENSIONS {
            let ext_key = format!(r"Software\Classes\{extension}");
            if reg_query_default(&ext_key).as_deref() == Some(PROG_ID) {
                reg_delete_value(&ext_key, None);
            }
            reg_delete_value(&format!(r"{ext_key}\OpenWithProgids"), Some(PROG_ID));
        }
        notify_shell();
        Ok(())
    }
}

/// Opens the Windows "Default apps" settings page so the user can confirm
/// Ferrite as the default handler after registering its capabilities.
pub(crate) fn open_default_apps_settings() -> Result<(), String> {
    #[cfg(not(windows))]
    {
        Err("默认应用设置页仅适用于 Windows".to_owned())
    }
    #[cfg(windows)]
    {
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut c_void,
                operation: *const u16,
                file: *const u16,
                parameters: *const u16,
                directory: *const u16,
                show_cmd: i32,
            ) -> *mut c_void;
        }
        const SW_SHOWNORMAL: i32 = 1;
        let verb = wide("open");
        let target = wide("ms-settings:defaultapps");
        // SAFETY: all string buffers are live NUL-terminated UTF-16 strings;
        // ShellExecuteW opens the registered ms-settings handler directly
        // without spawning a visible cmd.exe window.
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize > 32 {
            Ok(())
        } else {
            Err(format!(
                "无法打开默认应用设置（ShellExecute 返回 {}）",
                result as isize
            ))
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn registered_extensions_include_common_text_formats() {
        assert!(ASSOCIATED_EXTENSIONS.contains(&".txt"));
        assert!(ASSOCIATED_EXTENSIONS.contains(&".md"));
        assert!(ASSOCIATED_EXTENSIONS.contains(&".json"));
        assert_eq!(PROG_ID, "Ferrite.TextFile");
    }
}
