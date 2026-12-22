//! Extra gate for automated checks. Never run an association just because
//! the file's name, menu title or default canonical verb looks familiar.
use crate::{AppResult, shell::error, snapshot::Bound};
use std::{
    cell::RefCell,
    ffi::{OsStr, OsString},
    fs::File,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::Path,
};
use windows::{
    Win32::{Storage::FileSystem::FILE_SHARE_READ, System::Com::*, UI::Shell::*},
    core::{HSTRING, Interface},
};

struct Witness {
    exe: Bound,
    link: Bound,
    folder: Bound,
    args: &'static str,
}
thread_local! {
    static CURRENT:RefCell<Option<Witness>>=const{RefCell::new(None)};
}
pub fn arm(exe: &Path, link: &Path, folder: &Path) -> AppResult<()> {
    register(exe, link, folder, "--启动 \"带 空格\"")
}
pub fn register(exe: &Path, link: &Path, folder: &Path, args: &'static str) -> AppResult<()> {
    CURRENT.replace(Some(Witness {
        exe: Bound::capture(exe)?,
        link: Bound::capture(link)?,
        folder: Bound::directory(folder)?,
        args,
    }));
    Ok(())
}

fn pin(bound: &Bound) -> AppResult<File> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&bound.source)
        .map_err(|e| e.to_string())?;
    bound.validate()?;
    Ok(file)
}

pub fn gate(name: &OsStr) -> AppResult<Vec<File>> {
    if !crate::session::isolated() {
        return Ok(vec![]);
    }
    let (exe, link, folder, expected) = CURRENT
        .with_borrow(|current| {
            current
                .as_ref()
                .map(|w| (w.exe.clone(), w.link.clone(), w.folder.clone(), w.args))
        })
        .ok_or("未登记检查见证程序")?;
    let mut locks = vec![pin(&exe)?];
    if name == exe.source {
        return Ok(locks);
    }
    if name != link.source {
        return Err("拒绝检查程序以外的打开操作".into());
    }
    locks.push(pin(&link)?);
    locks.push(folder.lock_directory()?);
    let mut target = [0u16; 32768];
    let mut args = [0u16; 128];
    let mut cwd = [0u16; 32768];
    unsafe {
        let obj: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(error)?;
        let file: IPersistFile = obj.cast().map_err(error)?;
        file.Load(&HSTRING::from(name), STGM_READ).map_err(error)?;
        obj.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .map_err(error)?;
        obj.GetArguments(&mut args).map_err(error)?;
        obj.GetWorkingDirectory(&mut cwd).map_err(error)?;
    }
    let field =
        |buf: &[u16]| OsString::from_wide(buf.split(|&ch| ch == 0).next().unwrap_or_default());
    if field(&target) != exe.source || field(&cwd) != folder.source || field(&args) != expected {
        return Err("见证快捷方式目标或启动参数不符".into());
    }
    Ok(locks)
}
