//! Managed, read-only artwork imports and the shared desktop/Dock body resolver.
use super::*;
use organizer::{Command, ItemId};
use std::{
    io::{Read, Write},
    os::windows::ffi::OsStringExt,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{GENERIC_READ, SIZE},
        Graphics::Imaging::*,
        System::Com::*,
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
    core::{Interface, PCWSTR},
};

const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_PIXELS: u64 = 32 * 1024 * 1024;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(super) struct Store {
    root: PathBuf,
    ephemeral: bool,
}

impl Store {
    pub(super) fn new(layout: Option<&Path>) -> Self {
        let root = layout
            .map(|layout| layout.with_extension("icons"))
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!(
                    "desktop-drawing-art-{}-{}",
                    std::process::id(),
                    sequence()
                ))
            });
        Self {
            root,
            ephemeral: layout.is_none(),
        }
    }

    fn open_token(&self, token: &Path) -> Result<PathBuf> {
        let name = token.file_name().ok_or("图标资源名无效")?;
        let recognized = token
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.strip_prefix("art-"))
            .and_then(|stem| stem.split_once('-'))
            .is_some_and(|(nonce, pid)| {
                nonce.len() == 28
                    && nonce.bytes().all(|b| b.is_ascii_hexdigit())
                    && !pid.is_empty()
                    && pid.bytes().all(|b| b.is_ascii_digit())
            });
        if token != Path::new(name) || !recognized || suffix(token).is_none() {
            return Err("图标覆盖不是受管理的图像资源".into());
        }
        Ok(self.root.join(name))
    }

    pub(super) fn stage(&self, source: &Path, size: i32) -> Result<StagedArt> {
        let format = suffix(source).ok_or("请选择 PNG、JPG、BMP 或 ICO 图像")?;
        if !source.is_absolute()
            || source
                .components()
                .any(|part| part == std::path::Component::ParentDir)
        {
            return Err("图标覆盖需要绝对图像路径".into());
        }
        let file = fs::File::open(source).map_err(|e| format!("无法读取选择的图像：{e}"))?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_FILE {
            return Err("图像须是小于 16 MB 的文件".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err("图像超过 16 MB".into());
        }
        fs::create_dir_all(&self.root)?;
        let token = PathBuf::from(format!(
            "art-{}-{}.{}",
            sequence(),
            std::process::id(),
            format
        ));
        let path = self.open_token(&token)?;
        let mut target = fs::File::create_new(&path)?;
        let staged = StagedArt {
            token,
            path,
            published: false,
        };
        target.write_all(&bytes)?;
        target.sync_all()?;
        drop(target);
        // Decode the exact staged asset, not a source that could change
        // between validation and the copy.
        self.decode(&staged.token, size)?;
        Ok(staged)
    }

    pub(super) fn decode(&self, token: &Path, size: i32) -> Result<Raster> {
        let path = self.open_token(token)?;
        read_body(&path, size)
    }

    pub(super) fn sweep_on_open(&self, referenced: impl Fn(&Path) -> bool) {
        if self.ephemeral {
            return;
        }
        // The layout lock is held before sweeping. Restart has no Undo
        // history; stale assets are otherwise retained through session Undo.
        let Ok(files) = fs::read_dir(&self.root) else {
            return;
        };
        for file in files.flatten() {
            let name = PathBuf::from(file.file_name());
            if self.open_token(&name).is_ok()
                && file.file_type().is_ok_and(|kind| kind.is_file())
                && !referenced(&name)
            {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if self.ephemeral
            && let Ok(files) = fs::read_dir(&self.root)
        {
            for file in files.flatten() {
                if self.open_token(Path::new(&file.file_name())).is_ok()
                    && file.file_type().is_ok_and(|kind| kind.is_file())
                {
                    let _ = fs::remove_file(file.path());
                }
            }
            let _ = fs::remove_dir(&self.root);
        }
    }
}

pub(super) struct StagedArt {
    token: PathBuf,
    path: PathBuf,
    published: bool,
}

impl StagedArt {
    fn token(&self) -> PathBuf {
        self.token.clone()
    }
    fn publish(mut self) {
        self.published = true;
    }
}

impl Drop for StagedArt {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn sequence() -> String {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros();
    format!(
        "{micros:020x}{:08x}",
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )
}

fn suffix(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?;
    ["png", "jpg", "jpeg", "bmp", "ico"]
        .into_iter()
        .find(|candidate| ext.eq_ignore_ascii_case(candidate))
}

fn read_body(path: &Path, size: i32) -> Result<Raster> {
    let wic: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let wide = shell::wide(path);
    let source = unsafe {
        let decoder = wic.CreateDecoderFromFilename(
            PCWSTR(wide.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let count = decoder.GetFrameCount()?.min(64);
        let mut largest: Option<(u64, u32, u32, IWICBitmapFrameDecode)> = None;
        for index in 0..count {
            let frame = decoder.GetFrame(index)?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height)?;
            let pixels = u64::from(width) * u64::from(height);
            if width > 0
                && height > 0
                && pixels <= MAX_PIXELS
                && largest.as_ref().is_none_or(|(area, ..)| pixels > *area)
            {
                largest = Some((pixels, width, height, frame));
            }
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ico"))
            {
                break;
            }
        }
        largest.ok_or("图像为空或尺寸超过限制")?
    };
    let (_, width, height, frame) = source;
    let square = u32::try_from(size)?;
    if square == 0 || square > 1024 {
        return Err("无效的目标图标尺寸".into());
    }
    let scale = f64::from(square) / f64::from(width.max(height));
    let fit = |dim: u32| {
        (f64::from(dim) * scale)
            .round()
            .clamp(1., f64::from(square)) as u32
    };
    let (w, h) = (fit(width), fit(height));
    let art = Raster::from_wic(
        &wic,
        &frame.cast::<IWICBitmapSource>()?,
        Some(SIZE {
            cx: w as i32,
            cy: h as i32,
        }),
    )?;
    let mut canvas = Raster {
        width: square,
        height: square,
        bytes: vec![0; (square * square * 4) as usize],
    };
    let x = (square - w) / 2;
    let y = (square - h) / 2;
    for (row, data) in art.bytes.chunks_exact((w * 4) as usize).enumerate() {
        let start = ((row + y as usize) * square as usize + x as usize) * 4;
        canvas.bytes[start..start + data.len()].copy_from_slice(data);
    }
    if canvas.alpha_bounds().is_none() {
        return Err("图像完全透明".into());
    }
    Ok(canvas)
}

pub(super) fn pick(window: HWND, root: Option<&Path>) -> Result<Option<PathBuf>> {
    unsafe {
        let picker: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        picker.SetOptions(
            picker.GetOptions()?
                | FOS_FORCEFILESYSTEM
                | FOS_FILEMUSTEXIST
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT,
        )?;
        picker.SetTitle(w!("选择图标图像"))?;
        picker.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("图像"),
            pszSpec: w!("*.png;*.jpg;*.jpeg;*.bmp;*.ico"),
        }])?;
        if let Some(root) = root {
            let item = shell::drag_drop::resolve(root)?;
            picker.SetFolder(&item)?;
        }
        match picker.Show(Some(window)) {
            Err(error) if shell::operation_cancelled(&error) => return Ok(None),
            result => result?,
        }
        let path = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let file = PathBuf::from(std::ffi::OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(file))
    }
}

struct Variant {
    asset: PathBuf,
    source: PathBuf,
    size: i32,
    raster: Raster,
}

#[derive(Default)]
pub(super) struct Cache {
    dirty: bool,
    invalidated: BTreeSet<usize>,
    variants: BTreeMap<usize, Variant>,
}

impl Cache {
    pub(super) fn dirty(&mut self) {
        self.dirty = true;
    }
    pub(super) fn invalidate(&mut self, id: usize) {
        self.dirty = true;
        self.invalidated.insert(id);
    }
    pub(super) fn raster(&self, id: usize) -> Option<&Raster> {
        self.variants.get(&id).map(|variant| &variant.raster)
    }

    pub(super) fn sync(
        &mut self,
        host: &dyn Host,
        workspace: &Workspace,
        entries: &[Entry],
        size: i32,
        render: &mut Render,
    ) -> Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let snapshot = workspace.model.snapshot();
        let art: BTreeMap<_, _> = snapshot
            .items
            .iter()
            .filter_map(|row| {
                row.icon_override
                    .as_ref()
                    .map(|token| (&row.item.id, token))
            })
            .collect();
        let mut previous = std::mem::take(&mut self.variants);
        let invalidated = std::mem::take(&mut self.invalidated);
        for entry in entries {
            let Some(asset) = art.get(&entry.identity) else {
                continue;
            };
            if let Some(variant) = previous.remove(&entry.id)
                && variant.asset == **asset
                && variant.source == entry.path
                && variant.size == size
                && !invalidated.contains(&entry.id)
            {
                self.variants.insert(entry.id, variant);
                continue;
            }
            match workspace.art.decode(asset, size) {
                Ok(mut raster) => {
                    host.decorate_art(&entry.path, &mut raster);
                    if render.replace_icon(entry.id, &raster).is_err() {
                        render.reset();
                    }
                    self.variants.insert(
                        entry.id,
                        Variant {
                            asset: (*asset).clone(),
                            source: entry.path.clone(),
                            size,
                            raster,
                        },
                    );
                }
                Err(error) => {
                    // An asset removed outside the app should not stop the
                    // desktop or its recovery. The user can clear the link.
                    eprintln!("无法读取自定义图标：{error}");
                    if render.replace_icon(entry.id, &entry.icon).is_err() {
                        render.reset();
                    }
                }
            }
        }
        for entry in entries
            .iter()
            .filter(|entry| previous.contains_key(&entry.id))
        {
            if render.replace_icon(entry.id, &entry.icon).is_err() {
                render.reset();
            }
        }
        self.dirty = false;
        Ok(())
    }
}

impl Model {
    pub(super) fn set_art(
        &mut self,
        host: &dyn Host,
        item: ItemId,
        source: Option<PathBuf>,
    ) -> Result<organizer::Commit> {
        if !self.entries.iter().any(|entry| entry.identity == item) {
            return Err("项目已不在桌面".into());
        }
        let workspace = self.organizer.as_ref().ok_or("当前图层未启用外观设置")?;
        let staged = source
            .as_deref()
            .map(|path| {
                host.allow_art_source(path)?;
                workspace.art.stage(path, self.profile.icon)
            })
            .transpose()?;
        let result = self.commit_organizer(Command::SetIcon {
            item,
            icon: staged.as_ref().map(StagedArt::token),
        })?;
        if let Some(staged) = staged {
            staged.publish();
        }
        Ok(result)
    }
}

const CHOOSE: u32 = 1;
const RESTORE: u32 = 2;
const MOVE_HOME: u32 = 3;
const RELEASE: u32 = 4;
const REVEAL: u32 = 5;
const FORGET: u32 = 6;

impl Window {
    pub(super) fn app_actions(&self, ids: &[usize]) -> Vec<shell::AppMenuItem<'static>> {
        let model = self.model.borrow();
        let Some(workspace) = &model.organizer else {
            return Vec::new();
        };
        let current = workspace.model.snapshot();
        let mut actions = Vec::new();
        let mut push = |id, label, enabled| actions.push(shell::AppMenuItem { id, label, enabled });
        if !current.boxes.is_empty() {
            push(MOVE_HOME, "移至盒子…\tCtrl+M", true);
        }
        if ids.iter().any(|id| {
            model
                .geometry
                .homes
                .get(id)
                .is_some_and(|(_, home)| matches!(home, Home::Box(_)))
        }) {
            push(RELEASE, "移出盒子", true);
        }
        if let [id] = ids
            && let Some(row) = model.entries.iter().find(|row| row.id == *id)
        {
            push(CHOOSE, "更换图标…", true);
            if current
                .items
                .iter()
                .any(|item| item.item.id == row.identity && item.icon_override.is_some())
            {
                push(RESTORE, "恢复默认图标", true);
            }
            if row.external.is_some() {
                push(FORGET, "取消引用（保留原文件）", true);
            }
            if model.live && row.path.is_absolute() {
                push(REVEAL, "打开所在位置", true);
            }
        }
        actions
    }

    pub(super) fn execute_app_action(
        &self,
        window: HWND,
        action: u32,
        ids: &[usize],
    ) -> Result<(&'static str, Option<String>)> {
        let verb = match action {
            CHOOSE | RESTORE => {
                let [id] = ids else {
                    return Err("请选择一个项目".into());
                };
                let item = self
                    .model
                    .borrow()
                    .entries
                    .iter()
                    .find(|row| row.id == *id)
                    .map(|row| row.identity.clone())
                    .ok_or("项目已不在桌面")?;
                let source = if action == CHOOSE {
                    let Some(path) = pick(window, self.host.picker_root())? else {
                        return Ok(("dismissed", None));
                    };
                    Some(path)
                } else {
                    None
                };
                self.model.borrow_mut().set_art(&*self.host, item, source)?;
                if action == CHOOSE {
                    "set-icon"
                } else {
                    "restore-icon"
                }
            }
            MOVE_HOME => {
                self.execute_organizer(window, organization::Intent::MoveMenu)?;
                "move-home"
            }
            RELEASE => {
                let mut model = self.model.borrow_mut();
                let items = model.geometry.selected_moving_home(
                    &model.visuals,
                    &ids.iter().copied().collect(),
                    Home::Desktop,
                );
                if !items.is_empty() {
                    model.commit_organizer(Command::PlaceItems {
                        items,
                        home: Home::Desktop,
                        before: None,
                    })?;
                }
                "release"
            }
            FORGET => {
                let [id] = ids else {
                    return Err("请选择一个外部项目".into());
                };
                let mut model = self.model.borrow_mut();
                let item = model
                    .entries
                    .iter()
                    .find(|row| row.id == *id && row.external.is_some())
                    .ok_or("该项目不是外部引用")?
                    .identity
                    .clone();
                model.commit_organizer(Command::ForgetExternal { item })?;
                self.host.install_external(&model.entries);
                "forget-reference"
            }
            REVEAL => {
                let [id] = ids else {
                    return Err("请选择一个项目".into());
                };
                let path = self.model.borrow().paths(&[*id])?.remove(0);
                self.host.reveal(&path)?;
                "reveal"
            }
            _ => return Ok(("blocked", None)),
        };
        Ok(("invoked", Some(verb.into())))
    }
}
