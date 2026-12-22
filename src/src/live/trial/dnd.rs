//! One copy, two roots, three permitted routes. These objects cannot be
//! constructed from command-line paths or on the input desktop.
use super::{
    desktop_matches,
    samples::{pin_dirs, single_file},
};
use crate::{AppResult, Item, fixture, shell, snapshot::Bound};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::Write,
    os::windows::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows::Win32::{Storage::FileSystem::*, System::Com::CoCreateGuid};

const OUT: &str = "01 桌面.txt";
const FOLDER: &str = "02 收件夹";
const IN: &str = "03 窗口.txt";
const LAYER: &str = "layer";
const PEER: &str = "peer";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Route {
    Out,
    Blank,
    Folder,
}

pub(crate) fn private() -> AppResult<()> {
    if !crate::session::isolated() {
        return Err("需要私有检查进程".into());
    }
    desktop_matches(true)
}

struct Pinned {
    bound: Bound,
    handle: File,
}

impl Pinned {
    fn make(root: &Bound, name: &str, payload: &[u8]) -> AppResult<Self> {
        let path = Path::new(&root.source).join(name);
        let mut writer = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)
            .map_err(|_| "样本创建失败")?;
        writer
            .write_all(payload)
            .and_then(|_| writer.sync_all())
            .map_err(|_| "样本写入失败")?;
        single_file(&writer)?;
        // A writer handle can prevent a native COPY from opening its source.
        // Remember its file ID before closing; never adopt a name replacement.
        let initial = root.child(&path)?.version.ok_or("原件身份不可用")?;
        drop(writer);
        let file = Self::pin(root, &path)?;
        if !file.bound.version.is_some_and(|v| v.same_file(&initial)) {
            return Err("样本被替换".into());
        }
        file.verify(payload)?;
        Ok(file)
    }

    fn pin(root: &Bound, path: &Path) -> AppResult<Self> {
        let handle = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).0)
            .open(path)
            .map_err(|_| "无法锁定试验样本")?;
        single_file(&handle)?;
        let bound = root.child(path)?;
        Ok(Self { bound, handle })
    }

    fn verify(&self, payload: &[u8]) -> AppResult<()> {
        self.bound.validate()?;
        single_file(&self.handle)?;
        let mut data = vec![0; payload.len() + 1];
        if !self
            .handle
            .seek_read(&mut data, 0)
            .is_ok_and(|n| n == payload.len() && &data[..n] == payload)
        {
            return Err("投放样本内容不符".into());
        }
        Ok(())
    }

    fn item(&self, name: &str) -> Item {
        Item {
            name: name.into(),
            source: self.bound.source.clone(),
        }
    }
}

pub(crate) struct Pair {
    pub route: Route,
    base: PathBuf,
    nonce: String,
    _pins: Vec<File>,
    layer: Bound,
    peer: Bound,
    folder: Bound,
    outgoing: Pinned,
    incoming: Pinned,
    copy: Option<Pinned>,
}

fn inventory(dir: &Path, names: &[&str]) -> AppResult<()> {
    // Never stat an unexpected entry.
    let mut remaining = names.to_vec();
    for row in fs::read_dir(dir).map_err(|_| "样本目录读取失败")? {
        let name = row.map_err(|_| "目录项读取失败")?.file_name();
        let index = remaining
            .iter()
            .position(|n| name == *n)
            .ok_or("样本目录存在额外对象")?;
        remaining.swap_remove(index);
    }
    if !remaining.is_empty() {
        return Err("样本目录不完整".into());
    }
    Ok(())
}

impl Pair {
    pub(crate) fn new(route: Route) -> AppResult<Self> {
        private()?;
        let mut base = fixture::target()?;
        let mut pins = pin_dirs(&base)?;
        for part in ["sa-1213", "dndtrial"] {
            base.push(part);
            if let Err(e) = fs::create_dir(&base)
                && e.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err("无法创建投放证据目录".into());
            }
            pins.push(Bound::directory(&base)?.lock_directory()?);
        }
        let nonce = format!("{:?}", unsafe { CoCreateGuid() }.map_err(shell::error)?);
        base.push(format!("samples-{nonce}"));
        let mut dir = |path: &Path| -> AppResult<Bound> {
            fs::create_dir(path).map_err(|_| "无法独占创建投放目录")?;
            let bound = Bound::directory(path)?;
            pins.push(bound.lock_directory()?);
            Ok(bound)
        };
        dir(&base)?;
        let layer = dir(&base.join(LAYER))?;
        let peer = dir(&base.join(PEER))?;
        let folder = dir(&base.join(LAYER).join(FOLDER))?;
        let outgoing = Pinned::make(&layer, OUT, &payload(&nonce, OUT))?;
        let incoming = Pinned::make(&peer, IN, &payload(&nonce, IN))?;
        let pair = Self {
            route,
            base,
            nonce,
            _pins: pins,
            layer,
            peer,
            folder,
            outgoing,
            incoming,
            copy: None,
        };
        pair.verify()?;
        println!(
            r#"{{"dnd":"pair","id":"{}","path":"target/sa-1213/dndtrial/samples-{}","route":"{route:?}","source":"{}","destination":"{}","source_id":"{}","target_id":"{}"}}"#,
            pair.nonce,
            pair.nonce,
            pair.relative(pair.source()),
            pair.relative(&pair.output()),
            pair.original().bound.version.unwrap().recovery_identity(),
            pair.target().version.unwrap().recovery_identity()
        );
        Ok(pair)
    }

    fn relative(&self, name: &OsStr) -> String {
        Path::new(name)
            .strip_prefix(&self.base)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    }

    pub(crate) fn verify(&self) -> AppResult<()> {
        private()?;
        for dir in [&self.layer, &self.peer, &self.folder] {
            dir.validate()?;
            Bound::directory(Path::new(&dir.source))?;
        }
        inventory(&self.base, &[LAYER, PEER])?;
        let mut layer = vec![OUT, FOLDER];
        let mut peer = vec![IN];
        let mut folder = vec![];
        if self.copy.is_some() {
            match self.route {
                Route::Out => peer.push(OUT),
                Route::Blank => layer.push(IN),
                Route::Folder => folder.push(IN),
            }
        }
        for (root, names) in [
            (&self.layer, layer),
            (&self.peer, peer),
            (&self.folder, folder),
        ] {
            inventory(Path::new(&root.source), &names)?;
        }
        self.outgoing.verify(&payload(&self.nonce, OUT))?;
        self.incoming.verify(&payload(&self.nonce, IN))?;
        if let Some(copy) = &self.copy {
            copy.verify(&payload(&self.nonce, self.leaf()))?;
        }
        Ok(())
    }

    fn leaf(&self) -> &'static str {
        if self.route == Route::Out { OUT } else { IN }
    }
    fn original(&self) -> &Pinned {
        if self.route == Route::Out {
            &self.outgoing
        } else {
            &self.incoming
        }
    }
    pub(crate) fn source(&self) -> &OsString {
        &self.original().bound.source
    }
    pub(crate) fn other(&self) -> &OsString {
        if self.route == Route::Out {
            &self.incoming.bound.source
        } else {
            &self.outgoing.bound.source
        }
    }
    pub(crate) fn target(&self) -> &Bound {
        match self.route {
            Route::Out => &self.peer,
            Route::Blank => &self.layer,
            Route::Folder => &self.folder,
        }
    }
    pub(crate) fn output(&self) -> OsString {
        Path::new(&self.target().source)
            .join(self.leaf())
            .into_os_string()
    }

    pub(crate) fn items(&self, layer: bool) -> Vec<Item> {
        let mut list = if layer {
            vec![
                self.outgoing.item(OUT),
                Item {
                    name: FOLDER.into(),
                    source: self.folder.source.clone(),
                },
            ]
        } else {
            vec![self.incoming.item(IN)]
        };
        if let Some(copy) = &self.copy
            && self.route != Route::Folder
            && layer == (self.route == Route::Blank)
        {
            list.push(copy.item(self.leaf()));
        }
        list
    }

    pub(crate) fn confirm(&mut self) -> AppResult<()> {
        private()?;
        let path = self.output();
        let copy = Pinned::pin(self.target(), Path::new(&path))?;
        let id = copy.bound.version.ok_or("副本身份不可用")?;
        if [self.outgoing.bound.version, self.incoming.bound.version]
            .into_iter()
            .flatten()
            .any(|v| v.same_file(&id))
        {
            return Err("不是独立副本".into());
        }
        self.copy = Some(copy);
        self.verify()?;
        println!(
            r#"{{"dnd":"files","id":"{}","source_preserved":true,"new_files":1,"files":3,"copy_id":"{}","bytes":{},"exact_content":true,"single_link":true}}"#,
            self.nonce,
            id.recovery_identity(),
            payload(&self.nonce, self.leaf()).len()
        );
        Ok(())
    }

    pub(crate) fn record_frame(&self, frame: &crate::pixels::Image) -> AppResult<()> {
        self.verify()?;
        let name = format!("samples-{}.png", self.nonce);
        let file = File::create_new(self.base.with_file_name(&name))
            .map_err(|_| "无法写入自绘图层证据")?;
        frame.write(file)?;
        println!(
            r#"{{"dnd":"frame","source":"own_dib","evidence":"target/sa-1213/dndtrial/{name}"}}"#
        );
        Ok(())
    }
}

fn payload(nonce: &str, name: &str) -> Vec<u8> {
    format!("{nonce}/{name}\r\n").into_bytes()
}
