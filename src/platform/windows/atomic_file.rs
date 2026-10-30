use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};

/// Publish a synced app-owned pending file within the same directory.
/// No replace/copy-across-volume flags: existing user files are never replaced.
pub fn publish(pending: &Path, destination: &Path) -> io::Result<()> {
    if pending.parent() != destination.parent() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "临时文件发布必须位于同一目录",
        ));
    }
    let encode = |path: &Path| -> io::Result<Vec<u16>> {
        let path = std::path::absolute(path)?;
        let mut value: Vec<_> = path.as_os_str().encode_wide().collect();
        if value.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "路径包含空字符",
            ));
        }
        if !value.starts_with(&[92, 92, 63, 92]) {
            let mut prefix: Vec<_> = "\\\\?\\".encode_utf16().collect();
            if value.starts_with(&[92, 92]) {
                prefix.extend("UNC\\".encode_utf16());
                value.drain(..2);
            }
            prefix.extend(value);
            value = prefix;
        }
        value.push(0);
        Ok(value)
    };
    let pending = encode(pending)?;
    let destination = encode(destination)?;
    // SAFETY: owned, NUL-terminated absolute UTF-16 buffers live through the call;
    // no delayed move, deletion, replacement, HWND or borrowed pointer is retained.
    if unsafe {
        MoveFileExW(
            pending.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
