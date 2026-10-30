//! Owns only our named HKCU Run value. No startup write occurs during launch.
use super::wide;
use crate::application::{AppResult, ports::StartupRegistration};
use std::{
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::*, System::Registry::*};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "RustDesktopOrganizer";
pub(super) struct Startup {
    command: Result<String, String>,
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
fn status(code: WIN32_ERROR) -> AppResult<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(code as i32).into())
    }
}
fn command(executable: &Path, config: &Path) -> AppResult<String> {
    let quote = |path: &Path| -> AppResult<String> {
        let value = path.to_str().ok_or("启动路径包含无法编码的字符")?;
        if !path.is_absolute() || value.contains(['"', '\0']) || value.ends_with('\\') {
            return Err("启动程序和配置必须使用有效的绝对文件路径".into());
        }
        Ok(format!("\"{value}\""))
    };
    let command = format!(
        "{} --workspace --config {}",
        quote(executable)?,
        quote(config)?
    );
    // HKCU Run documents a 260-character command limit.
    if command.encode_utf16().count() > 260 {
        return Err("程序和配置路径组成的启动命令超过 260 字符，请使用较短的路径".into());
    }
    Ok(command)
}
fn registered(value: Option<&[u16]>, expected: &str) -> AppResult<bool> {
    let Some(value) = value else { return Ok(false) };
    if value != wide(expected) {
        return Err(
            "同名启动项与当前程序或配置路径不同；请先在系统中检查 RustDesktopOrganizer 启动项"
                .into(),
        );
    }
    Ok(true)
}
impl Startup {
    pub fn new(executable: &Path, config: &Path) -> Self {
        // An unavailable optional setting must not prevent the app from running.
        Self {
            command: command(executable, config).map_err(|error| error.to_string()),
        }
    }
    fn command(&self) -> AppResult<&str> {
        self.command
            .as_deref()
            .map_err(|error| error.to_owned().into())
    }
    fn read(&self) -> AppResult<Option<Vec<u16>>> {
        unsafe {
            let mut bytes = 0;
            let result = RegGetValueW(
                HKEY_CURRENT_USER,
                wide(RUN).as_ptr(),
                wide(VALUE).as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                null_mut(),
                &mut bytes,
            );
            if result == ERROR_FILE_NOT_FOUND || result == ERROR_PATH_NOT_FOUND {
                return Ok(None);
            }
            status(result)?;
            if bytes == 0 || bytes > 65536 || bytes % 2 != 0 {
                return Err("启动项数据大小无效".into());
            }
            let mut data = vec![0u16; bytes as usize / 2];
            status(RegGetValueW(
                HKEY_CURRENT_USER,
                wide(RUN).as_ptr(),
                wide(VALUE).as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            ))?;
            data.truncate(bytes as usize / 2);
            Ok(Some(data))
        }
    }
}
impl StartupRegistration for Startup {
    fn enabled(&self) -> AppResult<bool> {
        registered(self.read()?.as_deref(), self.command()?)
    }
    fn set_enabled(&mut self, enabled: bool) -> AppResult<()> {
        if self.enabled()? == enabled {
            return Ok(());
        }
        unsafe {
            let mut handle = null_mut();
            if enabled {
                status(RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    wide(RUN).as_ptr(),
                    0,
                    null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    null(),
                    &mut handle,
                    null_mut(),
                ))?;
                let key = Key(handle);
                let data = wide(self.command()?);
                status(RegSetValueExW(
                    key.0,
                    wide(VALUE).as_ptr(),
                    0,
                    REG_SZ,
                    data.as_ptr().cast(),
                    (data.len() * 2) as u32,
                ))?;
            } else {
                let result = RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    wide(RUN).as_ptr(),
                    0,
                    KEY_SET_VALUE,
                    &mut handle,
                );
                if result == ERROR_FILE_NOT_FOUND {
                    return Ok(());
                }
                status(result)?;
                let key = Key(handle);
                let result = RegDeleteValueW(key.0, wide(VALUE).as_ptr());
                if result != ERROR_FILE_NOT_FOUND {
                    status(result)?;
                }
            }
        }
        if self.enabled()? != enabled {
            return Err("启动项更改后校验失败".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_command_preserves_spaces_and_unicode_and_rejects_foreign_values() {
        let text = command(
            Path::new(r"D:\软件 测试\organizer.exe"),
            Path::new(r"C:\Users\A B\layout.json"),
        )
        .unwrap();
        assert_eq!(
            text,
            "\"D:\\软件 测试\\organizer.exe\" --workspace --config \"C:\\Users\\A B\\layout.json\""
        );
        assert!(!registered(None, &text).unwrap());
        let long = format!("D:\\{}\\program.exe", "x".repeat(250));
        let unavailable = Startup::new(Path::new(&long), Path::new(r"D:\config.json"));
        assert!(unavailable.command().is_err());
        assert!(registered(Some(&wide(&text)), &text).unwrap());
        assert!(registered(Some(&wide("another.exe")), &text).is_err());
        assert!(command(Path::new("relative.exe"), Path::new(r"D:\config.json")).is_err());
        assert!(command(Path::new("D:\\bad\"path.exe"), Path::new(r"D:\config.json")).is_err());
    }
}
