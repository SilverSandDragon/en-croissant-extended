use std::path::PathBuf;

fn current_exe_path() -> Result<PathBuf, String> {
    tauri::utils::platform::current_exe().map_err(|e| format!("Failed to resolve executable path: {e}"))
}

#[cfg(windows)]
mod platform {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    const HKEY_CURRENT_USER: isize = 0x80000001u32 as i32 as isize;
    const KEY_READ: u32 = 0x20019;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: u32 = 0;
    const ERROR_FILE_NOT_FOUND: u32 = 2;

    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "EnCroissant";

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hKey: isize,
            lpSubKey: *const u16,
            ulOptions: u32,
            samDesired: u32,
            phkResult: *mut isize,
        ) -> u32;

        fn RegCreateKeyExW(
            hKey: isize,
            lpSubKey: *const u16,
            Reserved: u32,
            lpClass: *const u16,
            dwOptions: u32,
            samDesired: u32,
            lpSecurityAttributes: *const core::ffi::c_void,
            phkResult: *mut isize,
            lpdwDisposition: *mut u32,
        ) -> u32;

        fn RegSetValueExW(
            hKey: isize,
            lpValueName: *const u16,
            Reserved: u32,
            dwType: u32,
            lpData: *const u8,
            cbData: u32,
        ) -> u32;

        fn RegQueryValueExW(
            hKey: isize,
            lpValueName: *const u16,
            lpReserved: *const u32,
            lpType: *mut u32,
            lpData: *mut u8,
            lpcbData: *mut u32,
        ) -> u32;

        fn RegDeleteValueW(hKey: isize, lpValueName: *const u16) -> u32;

        fn RegCloseKey(hKey: isize) -> u32;
    }

    pub(crate) fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    pub(crate) fn query_value_exists(subkey: &str, value_name: &str) -> Result<bool, String> {
        let subkey_w = to_wide(subkey);
        let value_w = to_wide(value_name);
        let mut hkey: isize = 0;

        let open_rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if open_rc == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if open_rc != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW failed with error code {open_rc}"));
        }

        let mut reg_type: u32 = 0;
        let mut data_len: u32 = 0;
        let query_rc = unsafe {
            RegQueryValueExW(
                hkey,
                value_w.as_ptr(),
                ptr::null(),
                &mut reg_type,
                ptr::null_mut(),
                &mut data_len,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }

        if query_rc == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if query_rc != ERROR_SUCCESS {
            return Err(format!("RegQueryValueExW failed with error code {query_rc}"));
        }
        Ok(reg_type == REG_SZ && data_len > 2)
    }

    pub(crate) fn set_string_value(subkey: &str, value_name: &str, data: &str) -> Result<(), String> {
        let subkey_w = to_wide(subkey);
        let value_w = to_wide(value_name);
        let data_w = to_wide(data);
        let mut hkey: isize = 0;
        let mut disposition: u32 = 0;

        let create_rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                ptr::null(),
                0,
                KEY_SET_VALUE,
                ptr::null(),
                &mut hkey,
                &mut disposition,
            )
        };
        if create_rc != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyExW failed with error code {create_rc}"));
        }

        let set_rc = unsafe {
            RegSetValueExW(
                hkey,
                value_w.as_ptr(),
                0,
                REG_SZ,
                data_w.as_ptr() as *const u8,
                (data_w.len() * 2) as u32,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }

        if set_rc != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW failed with error code {set_rc}"));
        }
        Ok(())
    }

    pub(crate) fn delete_value(subkey: &str, value_name: &str) -> Result<(), String> {
        let subkey_w = to_wide(subkey);
        let value_w = to_wide(value_name);
        let mut hkey: isize = 0;

        let open_rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if open_rc == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if open_rc != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW failed with error code {open_rc}"));
        }

        let del_rc = unsafe { RegDeleteValueW(hkey, value_w.as_ptr()) };
        unsafe {
            RegCloseKey(hkey);
        }

        if del_rc != ERROR_SUCCESS && del_rc != ERROR_FILE_NOT_FOUND {
            return Err(format!("RegDeleteValueW failed with error code {del_rc}"));
        }
        Ok(())
    }

    pub fn is_enabled() -> Result<bool, String> {
        query_value_exists(RUN_SUBKEY, VALUE_NAME)
    }

    pub fn set_enabled(enabled: bool, exe: &Path) -> Result<(), String> {
        if enabled {
            let cmd = format!("\"{}\"", exe.display());
            set_string_value(RUN_SUBKEY, VALUE_NAME, &cmd)
        } else {
            delete_value(RUN_SUBKEY, VALUE_NAME)
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::fs;
    use std::path::{Path, PathBuf};

    fn autostart_file() -> Result<PathBuf, String> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .ok_or_else(|| "Could not resolve ~/.config directory".to_string())?;
        Ok(base.join("autostart").join("en-croissant.desktop"))
    }

    pub fn is_enabled() -> Result<bool, String> {
        Ok(autostart_file()?.is_file())
    }

    pub fn set_enabled(enabled: bool, exe: &Path) -> Result<(), String> {
        let file = autostart_file()?;
        if enabled {
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let content = format!(
                "[Desktop Entry]\nType=Application\nName=En Croissant\nExec=\"{}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                exe.display()
            );
            fs::write(&file, content).map_err(|e| e.to_string())
        } else {
            if file.exists() {
                fs::remove_file(&file).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::fs;
    use std::path::{Path, PathBuf};

    fn plist_file() -> Result<PathBuf, String> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "Could not resolve HOME directory".to_string())?;
        Ok(home
            .join("Library")
            .join("LaunchAgents")
            .join("org.encroissant.app.plist"))
    }

    pub fn is_enabled() -> Result<bool, String> {
        Ok(plist_file()?.is_file())
    }

    pub fn set_enabled(enabled: bool, exe: &Path) -> Result<(), String> {
        let file = plist_file()?;
        if enabled {
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let content = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>org.encroissant.app</string>\n  <key>ProgramArguments</key>\n  <array>\n    <string>{}</string>\n  </array>\n  <key>RunAtLoad</key>\n  <true/>\n</dict>\n</plist>\n",
                exe.display()
            );
            fs::write(&file, content).map_err(|e| e.to_string())
        } else {
            if file.exists() {
                fs::remove_file(&file).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
    }
}

/// Refreshes the registered executable path if autostart is already enabled (e.g. after moving or updating the app).
pub fn refresh_autostart_path_if_enabled() {
    if let Ok(true) = platform::is_enabled() {
        if let Ok(exe) = current_exe_path() {
            let _ = platform::set_enabled(true, &exe);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn get_autostart_enabled() -> Result<bool, String> {
    platform::is_enabled()
}

#[tauri::command]
#[specta::specta]
pub fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    let exe = current_exe_path()?;
    platform::set_enabled(enabled, &exe)?;
    platform::is_enabled()
}

#[cfg(all(test, windows))]
mod tests {
    use super::platform::*;

    #[test]
    fn windows_registry_autostart_query_and_encoding() {
        let wide = to_wide("EnCroissant");
        assert_eq!(wide.last().copied(), Some(0));
        assert_eq!(wide.len(), "EnCroissant".len() + 1);

        // Read-only FFI check against HKCU\Software\Classes\encroissant (accessible in sandbox).
        let missing = query_value_exists(
            r"Software\Classes\encroissant",
            "EnCroissant_NonExistent_Probe_Key",
        )
        .expect("query missing value");
        assert!(!missing);

        if let Ok(has_icon) = query_value_exists(r"Software\Classes\encroissant\DefaultIcon", "") {
            assert!(has_icon);
        }
    }
}
