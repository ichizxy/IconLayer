//! An opt-in, persistent, disposable file surface. The ordinary preview
//! keeps its original twelve samples, with no executable or extra labels.
use crate::{AppResult, Item, shell::error};
use std::{
    fs,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        System::Com::*,
        UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
    },
    core::{HSTRING, Interface, w},
};

pub(crate) fn shortcut(path: &Path, exe: &Path, folder: &Path) -> AppResult<()> {
    unsafe {
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(error)?;
        link.SetPath(&HSTRING::from(exe)).map_err(error)?;
        link.SetArguments(w!("--启动 \"带 空格\"")).map_err(error)?;
        link.SetWorkingDirectory(&HSTRING::from(folder))
            .map_err(error)?;
        link.SetShowCmd(SW_HIDE).map_err(error)?;
        let file: IPersistFile = link.cast().map_err(error)?;
        file.Save(&HSTRING::from(path), true).map_err(error)
    }
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn item(p: &Path) -> Item {
    Item {
        name: p.file_name().unwrap().to_string_lossy().into_owned(),
        source: p.into(),
    }
}

pub struct ShellSamples {
    pub dir: PathBuf,
    _lease: fs::File,
    _child_lease: fs::File,
    pub items: Vec<Item>,
    pub report: PathBuf,
    pub folder: PathBuf,
}
impl ShellSamples {
    pub fn create(interactive: bool) -> AppResult<Self> {
        let prefix = if interactive {
            "preview-shell"
        } else {
            "shell"
        };
        let dir = super::fresh_dir(prefix)?;
        let lease = crate::snapshot::Bound::directory(&dir)?.lock_directory()?;
        println!("Shell fixture: {}", super::evidence(&dir));
        let (exe, report) = super::receipt(&dir)?;
        let folder = dir.join("新建 目录");
        fs::create_dir(&folder).map_err(io)?;
        let child_lease = crate::snapshot::Bound::directory(&folder)?.lock_directory()?;
        let link = dir.join("测试启动.lnk");
        shortcut(&link, &exe, &folder)?;
        if crate::session::isolated() {
            super::witness::arm(&exe, &link, &folder)?;
        }
        let a = dir.join("甲 乙.txt");
        let b = dir.join("多选.txt");
        fs::write(&a, b"own transfer").map_err(io)?;
        fs::write(&b, b"second").map_err(io)?;
        let items = vec![item(&exe), item(&link), item(&a), item(&b), item(&folder)];
        Ok(Self {
            dir,
            _lease: lease,
            _child_lease: child_lease,
            items,
            report,
            folder,
        })
    }
}
