//! Per-user sign-in preference. Reading it never creates or repairs an entry.
//! Register the current executable only on an explicit settings change.
pub(crate) fn enabled() -> bool {
    native::enabled()
}

pub(crate) fn set(enabled: bool) -> Result<(), String> {
    native::set(enabled).map_err(|err| format!("无法更改登录启动设置，{err}"))
}

#[cfg(windows)]
mod native {
    use std::{env, io, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};
    use windows_sys::{
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS},
            System::Registry::{
                HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
                RegSetKeyValueW,
            },
        },
        core::{PCWSTR, w},
    };

    const KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const NAME: PCWSTR = w!("Clipline");

    fn command(path: &Path) -> io::Result<Vec<u16>> {
        let mut value = vec![b'"' as u16];
        value.extend(path.as_os_str().encode_wide());
        value.extend([b'"' as u16, 0]);
        if value.len() > 261 {
            return Err(io::Error::other(
                "程序路径超出 Windows 启动项的 260 字符限制",
            ));
        }
        Ok(value)
    }

    pub(super) fn enabled() -> bool {
        let Ok(expected) = env::current_exe().and_then(|path| command(&path)) else {
            return false;
        };
        let mut value = [0u16; 261];
        let mut bytes = size_of_val(&value) as u32;
        // SAFETY: static NUL-terminated names and a writable UTF-16 buffer
        // with its capacity specified in bytes. This query cannot create a key.
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                KEY,
                NAME,
                RRF_RT_REG_SZ,
                null_mut(),
                value.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        result == ERROR_SUCCESS && value.get(..bytes as usize / 2) == Some(expected.as_slice())
    }

    pub(super) fn set(enabled: bool) -> io::Result<()> {
        let result = if enabled {
            let value = command(&env::current_exe()?)?;
            // SAFETY: the quoted command lives through this synchronous call.
            // Include the required trailing UTF-16 NUL in the REG_SZ byte count.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    KEY,
                    NAME,
                    REG_SZ,
                    value.as_ptr().cast(),
                    size_of_val(value.as_slice()) as u32,
                )
            }
        } else {
            // SAFETY: remove just Clipline's named value from this user's Run key.
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME) }
        };
        if result == ERROR_SUCCESS
            || (!enabled && matches!(result, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND))
        {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(result as i32))
        }
    }

    #[cfg(test)]
    #[test]
    fn command_quotes_the_executable_and_terminates_the_string() {
        let value = command(Path::new(r"C:\程序 文件\Clipline.exe")).unwrap();
        assert_eq!(
            String::from_utf16(&value).unwrap(),
            "\"C:\\程序 文件\\Clipline.exe\"\0"
        );
        assert!(command(Path::new(&"x".repeat(259))).is_err());
    }
}

#[cfg(not(windows))]
mod native {
    use std::{
        env, fs,
        io::{self, Write},
        path::{Path, PathBuf},
    };

    fn entry() -> io::Result<PathBuf> {
        let dirs =
            directories::BaseDirs::new().ok_or_else(|| io::Error::other("找不到用户目录"))?;
        #[cfg(target_os = "macos")]
        return Ok(dirs
            .home_dir()
            .join("Library/LaunchAgents/com.clipline.desktop.login.plist"));
        #[cfg(not(target_os = "macos"))]
        Ok(dirs.config_dir().join("autostart/clipline.desktop"))
    }

    fn contents() -> io::Result<String> {
        let exe = env::current_exe()?;
        let path = exe
            .to_str()
            .filter(|s| !s.chars().any(char::is_control))
            .ok_or_else(|| io::Error::other("程序路径包含不支持的字符"))?;
        #[cfg(target_os = "macos")]
        {
            if path.contains("/AppTranslocation/") {
                return Err(io::Error::other("请将晾剪移到「应用程序」并重新打开"));
            }
            Ok(agent(path))
        }
        #[cfg(not(target_os = "macos"))]
        Ok(desktop(path))
    }

    // No launchctl bootstrap: login starts the app once, and quitting it
    // remains effective until the user next signs in.
    #[cfg(any(target_os = "macos", test))]
    fn agent(path: &str) -> String {
        let exe = path
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>com.clipline.desktop.login</string>
    <key>ProgramArguments</key><array><string>{exe}</string></array>
    <key>LimitLoadToSessionType</key><string>Aqua</string>
    <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
        )
    }

    #[cfg(any(not(target_os = "macos"), test))]
    fn desktop(path: &str) -> String {
        // Desktop Entry values are unescaped once before Exec quoting is
        // processed, hence two backslashes per command-line escape.
        let mut exe = String::new();
        for ch in path.chars() {
            match ch {
                '\\' => exe.push_str(r"\\\\"),
                '"' | '$' | '`' => {
                    exe.push_str(r"\\");
                    exe.push(ch);
                }
                '%' => exe.push_str("%%"),
                _ => exe.push(ch),
            }
        }
        format!(
            "[Desktop Entry]\nType=Application\nName=Clipline\nExec=\"{exe}\"\nTerminal=false\n"
        )
    }

    pub(super) fn enabled() -> bool {
        let (Ok(path), Ok(expected)) = (entry(), contents()) else {
            return false;
        };
        path.symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == expected.len() as u64)
            && fs::read_to_string(path).is_ok_and(|actual| actual == expected)
    }

    fn update(path: &Path, text: Option<&str>) -> io::Result<()> {
        let Some(text) = text else {
            return match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            };
        };
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("找不到登录启动目录"))?;
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(text.as_bytes())?;
        temp.persist(path)?;
        Ok(())
    }

    pub(super) fn set(enabled: bool) -> io::Result<()> {
        update(&entry()?, enabled.then(contents).transpose()?.as_deref())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn one_path_is_one_launch_argument() {
            let plist = agent("/Apps/A & B/<晾剪>.app/Contents/MacOS/Clipline");
            assert!(plist.contains("<array><string>/Apps/A &amp; B/&lt;晾剪&gt;.app/Contents/MacOS/Clipline</string></array>"));
            assert!(!plist.contains("KeepAlive"));
            let line = desktop("/Apps/50% \"A\"/$music/clipline");
            assert!(line.contains(r#"Exec="/Apps/50%% \\"A\\"/\\$music/clipline""#));
        }

        #[test]
        fn updates_only_the_requested_file_and_disable_is_idempotent() {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("test");
            let item = dir.join("example");
            update(&item, None).unwrap();
            assert!(!dir.exists());
            update(&item, Some("old")).unwrap();
            fs::write(dir.join("other"), "other").unwrap();
            update(&item, Some("updated")).unwrap();
            assert_eq!(fs::read_to_string(&item).unwrap(), "updated");
            update(&item, None).unwrap();
            update(&item, None).unwrap();
            assert!(!item.exists());
            assert_eq!(fs::read_to_string(dir.join("other")).unwrap(), "other");
        }
    }
}
