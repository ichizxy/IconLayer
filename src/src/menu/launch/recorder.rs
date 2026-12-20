//! Standalone fixture compiled only by process_tests. Never persist paths or arguments.
#![windows_subsystem = "windows"]

use std::{env, fs::OpenOptions, io::Write, path::Path};

fn main() -> std::io::Result<()> {
    let exe = env::current_exe()?;
    let mut args = env::args_os();
    let mut status = 0u8;
    if args.next().as_deref() != Some(exe.as_os_str()) {
        status |= 1;
    }
    if env::current_dir()? != Path::new(env!("EXPECTED_CWD")) {
        status |= 2;
    }
    let expected: &[&str] = match exe.file_name().and_then(|name| name.to_str()) {
        Some("应用 & 入口.exe") => &[],
        Some("命令 %1.exe") => &["中文 空格", "", "%1 & $file", "a\"b", "尾部\\"],
        _ => {
            status |= 4;
            &[]
        }
    };
    if !args.eq(expected.iter().copied().map(std::ffi::OsString::from)) {
        status |= 8;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(exe.with_extension("result"))?
        .write_all(&[status])
}
