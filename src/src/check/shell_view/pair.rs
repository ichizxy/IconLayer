//! Keep fresh directory and file leases until view and preview are gone.
use super::{AppResult, Bound, IsWindowVisible, Item, Probe, Window, local};
use crate::fixture::fixed::{self, FILES};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

pub(super) enum Study {
    Source,
    Owner,
    Services,
}

pub(super) struct Pair {
    pub root: PathBuf,
    pub paths: Vec<PathBuf>,
    pub dir: Bound,
    pub files: Vec<Bound>,
    leases: Vec<File>,
    _parents: Vec<File>,
}

fn allocate(study: Study) -> io::Result<(PathBuf, Vec<File>)> {
    let area = match study {
        Study::Source => "shell-view-20261212",
        Study::Owner => "shell-owner-20261212",
        Study::Services => "shell-services-20261212",
    };
    let mut path = crate::fixture::target().map_err(io::Error::other)?;
    let mut locks = fixed::chain(&path)?;
    let stamp = std::time::UNIX_EPOCH
        .elapsed()
        .map_err(io::Error::other)?
        .as_nanos();
    let name = format!("Pair-{}-{stamp}", std::process::id());
    for part in [area, "popup", &name] {
        path.push(part);
        match fs::create_dir(&path) {
            Ok(()) => (),
            Err(e) if part != name && e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        let next = fixed::chain(&path)?;
        fixed::require(next.len() == locks.len() + 1)?;
        locks = next;
    }
    println!(
        r#"{{"fixture":"target/{area}/popup/{name}","items":["Alpha 01.txt","Beta 02.txt"]}}"#
    );
    Ok((path, locks))
}

impl Pair {
    pub fn new(study: Study) -> AppResult<Self> {
        let (root, parents) = allocate(study).map_err(|e| format!("夹具目录不可用：{e}"))?;
        let dir = Bound::directory(&root)?;
        let mut files = Vec::new();
        let mut paths = Vec::new();
        let mut leases = Vec::new();
        for (name, bytes) in FILES {
            let path = root.join(name);
            let create = || -> io::Result<File> {
                let mut writer = File::options()
                    .create_new(true)
                    .read(true)
                    .write(true)
                    .share_mode(FILE_SHARE_READ.0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                    .open(&path)?;
                let created = fixed::info(&writer, false)?;
                writer.write_all(bytes)?;
                drop(writer);
                let file = fixed::read_lease(&path)?;
                // Last-write time can settle on closing the write handle.
                fixed::require(created[..3] == fixed::info(&file, false)?[..3])?;
                Ok(file)
            };
            leases.push(create().map_err(|e| format!("无法持锁新建夹具：{e}"))?);
            files.push(Bound::capture(&path)?);
            paths.push(path);
        }
        let pair = Self {
            root,
            paths,
            files,
            dir,
            leases,
            _parents: parents,
        };
        pair.verify()?;
        Ok(pair)
    }

    pub fn verify(&self) -> AppResult<()> {
        self.dir.validate().map_err(|_| "夹具目录身份改变")?;
        let mut seen = 0;
        for entry in self.root.read_dir().map_err(|_| "夹具目录不可读")? {
            let path = entry.map_err(|_| "不能枚举夹具目录")?.path();
            verify!(self.paths.contains(&path));
            seen += 1;
        }
        verify!(seen == FILES.len());
        for (i, (_, bytes)) in FILES.iter().enumerate() {
            self.files[i].validate().map_err(|_| "夹具文件身份改变")?;
            fixed::info(&self.leases[i], false).map_err(|_| "夹具文件不再独立")?;
            verify!(fs::read(&self.paths[i]).map_err(|_| "夹具文件不可读")? == *bytes);
        }
        Ok(())
    }

    pub fn preview(&self) -> AppResult<Probe<'_>> {
        let items = FILES
            .iter()
            .zip(&self.paths)
            .map(|(&(name, _), path)| Item {
                name: name.into(),
                source: path.as_os_str().into(),
            })
            .collect();
        let p = Probe {
            window: Window::new(items, false).map_err(|_| "隔离预览创建失败")?,
            dir: &self.root,
        };
        p.window.state.borrow_mut().single_click = false;
        let owner = p.window.hwnd;
        verify!(crate::session::isolated() && local(owner));
        let retry = p.show()?;
        verify!(unsafe { IsWindowVisible(owner) }.as_bool());
        println!(r#"{{"preview_visible":true,"startup_show_retry":{retry}}}"#);
        p.ready()?;
        Ok(p)
    }
}
