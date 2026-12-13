//! Preview-only data and actions. The Window/Surface know no fixture paths.
use crate::{
    Result,
    badge_settings::Appearances,
    desktop::{Area, Background, Profile, Raster},
    host::{Entry, Host, Ids, observe_file},
    shell::{self, FolderDrag, MenuAccess, MenuContext, MenuPolicy, PropertiesCommand, Rename},
};
use std::{
    fs,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, POINT},
        Graphics::Imaging::*,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
        },
        System::Com::*,
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{Interface, PCWSTR, w},
};

const MARKER: &str = ".self-draw-desktop-fixture";
const REPARSE_POINT: u32 = 0x400;
const OFFLINE: u32 = 0x1000;

fn reject_reparse(path: &Path) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_attributes() & (REPARSE_POINT | OFFLINE) != 0 {
        return Err(format!("夹具不允许重解析点或脱机路径：{}", path.display()).into());
    }
    Ok(metadata)
}

/// Open an ordinary, unaliased fixture file without allowing the name to be
/// replaced while the handle is held. A hard link is not a reparse point.
fn unaliased_file(path: &Path, read_contents: bool) -> Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    if read_contents {
        options.read(true);
    } else {
        options.access_mode(FILE_READ_ATTRIBUTES.0);
    }
    let file = options.open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)?;
    }
    if info.nNumberOfLinks != 1 || info.dwFileAttributes & (REPARSE_POINT | OFFLINE) != 0 {
        return Err(format!("样例不允许硬链接、重解析点或脱机文件：{}", path.display()).into());
    }
    Ok(file)
}

pub(crate) fn output_ready() -> Result<PathBuf> {
    let base = std::env::temp_dir().join("desktop-drawing").join("preview");
    for path in base.ancestors() {
        if path.exists() {
            reject_reparse(path)?;
        }
    }
    fs::create_dir_all(&base)?;
    Ok(base)
}

fn absolute(path: &Path) -> Result<PathBuf> {
    if path.components().any(|p| p == Component::ParentDir) {
        return Err("夹具路径不能使用 ..".into());
    }
    Ok(std::path::absolute(path)?)
}

pub(crate) fn report_path(path: &Path) -> Result<PathBuf> {
    let path = absolute(path)?;
    let base = output_ready()?;
    let parent = path.parent().ok_or("检查报告缺少文件名")?;
    if !(parent == base || parent.parent() == Some(base.as_path()))
        || !path.starts_with(&base)
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        return Err(format!("报告须为 {} 下的 JSON 文件", base.display()).into());
    }
    reject_reparse(parent)?;
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            if !reject_reparse(&path)?.is_file() {
                return Err("报告必须是普通文件".into());
            }
            unaliased_file(&path, false)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(path)
}

fn named_destination(path: &Path) -> Result<PathBuf> {
    // Resolve long/short aliases and the on-disk case of existing names.
    // For a not-yet-created file, canonicalize its validated parent.
    match fs::canonicalize(path) {
        Ok(existing) => Ok(existing),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = path.parent().ok_or("报告目录不存在")?;
            Ok(fs::canonicalize(parent)?.join(path.file_name().ok_or("报告文件名不存在")?))
        }
        Err(error) => Err(error.into()),
    }
}

fn same_windows_name(left: &std::ffi::OsStr, right: &std::ffi::OsStr) -> Result<bool> {
    use std::os::windows::ffi::OsStrExt;
    // Windows ordinal comparison follows the filesystem's case folding,
    // without lossy round-tripping through UTF-8 or applying a locale.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CompareStringOrdinal(
            lhs: *const u16,
            ll: i32,
            rhs: *const u16,
            rl: i32,
            ignore_case: i32,
        ) -> i32;
    }
    let a: Vec<_> = left.encode_wide().collect();
    let b: Vec<_> = right.encode_wide().collect();
    match unsafe {
        CompareStringOrdinal(
            a.as_ptr(),
            i32::try_from(a.len())?,
            b.as_ptr(),
            i32::try_from(b.len())?,
            1,
        )
    } {
        0 => Err(std::io::Error::last_os_error().into()),
        result => Ok(result == 2),
    }
}

pub(crate) fn validate_layout_destination(
    layout: &Path,
    inspect: Option<&Path>,
    fixture: &Path,
) -> Result<()> {
    let layout = named_destination(layout)?;
    let fixture = fs::canonicalize(fixture)?;
    let in_fixture = layout
        .ancestors()
        .skip(1)
        .map(|ancestor| same_windows_name(ancestor.as_os_str(), fixture.as_os_str()))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .any(|same| same);
    let same_report = if let Some(inspect) = inspect.map(named_destination).transpose()? {
        same_windows_name(layout.as_os_str(), inspect.as_os_str())?
            || matches!((observe_file(&layout), observe_file(&inspect)), (Some(left), Some(right)) if left.key == right.key)
    } else {
        false
    };
    if in_fixture || same_report {
        return Err("布局文件必须在夹具目录以外，且不能与检查报告共用文件".into());
    }
    Ok(())
}
pub(crate) struct Fixture {
    pub root: PathBuf,
}
impl Fixture {
    pub(crate) fn standalone() -> Result<Self> {
        let base = output_ready()?;
        let mut nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root = loop {
            let path = base.join(format!("desktop-drawing-{}-{nonce}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => nonce += 1,
                Err(e) => return Err(e.into()),
            }
        };
        fs::write(root.join("01 计划.txt"), "可用于测试选择与拖动。\r\n")?;
        fs::create_dir(root.join("02 资料"))?;
        fs::write(root.join("03 备忘.txt"), "可用于测试重命名。\r\n")?;
        fs::write(
            root.join("04 图标.ico"),
            include_bytes!("assets/desktop.ico"),
        )?;
        fs::write(
            root.join("05 项目清单.txt"),
            "预览文件与 Windows 桌面隔离。\r\n",
        )?;
        fs::write(root.join(MARKER), b"self-draw-desktop-fixture-v1")?;
        Ok(Self { root })
    }

    pub fn prepare(path: Option<PathBuf>) -> Result<Self> {
        let Some(path) = path else {
            return Self::standalone();
        };
        let base = output_ready()?;
        let root = absolute(&path)?;
        if root.parent() != Some(base.as_path()) || !reject_reparse(&root)?.is_dir() {
            return Err("预览只接受专用测试输出目录中的生成夹具".into());
        }
        let marker = root.join(MARKER);
        use std::io::Read;
        let mut content = Vec::new();
        unaliased_file(&marker, true)?
            .take(32)
            .read_to_end(&mut content)?;
        if content != b"self-draw-desktop-fixture-v1" {
            return Err("夹具标记无效；请使用 --new-fixture 创建新夹具".into());
        }
        Ok(Self { root })
    }
    fn validate(&self, path: &Path) -> Result<fs::Metadata> {
        reject_reparse(&self.root)?;
        let tail = path.strip_prefix(&self.root)?;
        let mut part = self.root.clone();
        for component in tail.components() {
            let Component::Normal(name) = component else {
                return Err("夹具路径越界".into());
            };
            part.push(name);
            reject_reparse(&part)?;
        }
        let metadata = reject_reparse(&part)?;
        if metadata.is_file() {
            unaliased_file(&part, false)?;
        }
        Ok(metadata)
    }

    pub(crate) fn item_paths(&self) -> Result<Vec<PathBuf>> {
        let mut paths = fs::read_dir(&self.root)?
            .map(|entry| entry.map(|p| p.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        paths.sort();
        paths.retain(|path| {
            !path
                .file_name()
                .is_some_and(|v| v == MARKER || v.eq_ignore_ascii_case("desktop.ini"))
        });
        Ok(paths)
    }

    fn validate_tree(&self, path: &Path) -> Result<()> {
        let mut pending = vec![path.to_owned()];
        for _ in 0..4096 {
            let Some(path) = pending.pop() else {
                return Ok(());
            };
            if self.validate(&path)?.is_dir() {
                for entry in fs::read_dir(path)? {
                    pending.push(entry?.path());
                }
            }
        }
        Err("夹具操作超过目录大小限制".into())
    }
    fn open_target(&self, path: &Path) -> Result<PathBuf> {
        if self.validate(path)?.is_dir()
            || path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("txt") || v.eq_ignore_ascii_case("ico"))
        {
            return Ok(path.to_owned());
        }
        if path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("lnk"))
        {
            unsafe {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                let persist: IPersistFile = link.cast()?;
                let name = shell::wide(path);
                persist.Load(PCWSTR(name.as_ptr()), STGM_READ)?;
                let mut target = [0u16; 260];
                link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
                let length = target.iter().position(|v| *v == 0).unwrap_or(target.len());
                if (1..259).contains(&length) {
                    let target = PathBuf::from(std::ffi::OsString::from_wide(&target[..length]));
                    // Never ask Shell to execute the LNK itself, its arbitrary
                    // arguments, or an executable target.
                    if self.validate(&target)?.is_dir()
                        || target
                            .extension()
                            .is_some_and(|v| v.eq_ignore_ascii_case("txt"))
                    {
                        return Ok(target);
                    }
                }
            }
        }
        Err("该样例不能打开：仅允许夹具内的目录、文本文档及指向二者的快捷方式".into())
    }

    fn property_file(&self, paths: &[PathBuf]) -> Result<fs::File> {
        let [path] = paths else {
            return Err("只可查看单个夹具文本文档的属性".into());
        };
        if path.parent() != Some(self.root.as_path())
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
            || !self.validate(path)?.is_file()
        {
            return Err("只可查看单个夹具文本文档的属性".into());
        }
        // The system sheet has write-capable tabs. Give it only an ordinary
        // fixture file and exclude aliases to files outside the fixture.
        // Do not allow the selected file to be replaced during invocation.
        unaliased_file(path, true)
    }
}

pub(crate) struct PreviewHost {
    fixture: Fixture,
    wic: IWICImagingFactory,
    native_fixture_menu: bool,
    badges: Appearances,
}
impl PreviewHost {
    pub(crate) fn standalone(fixture: Fixture) -> Result<Self> {
        Ok(Self {
            fixture,
            wic: unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? },
            native_fixture_menu: false,
            badges: Appearances::default(),
        })
    }
    pub(crate) fn with_native_fixture_menu(mut self, enabled: bool) -> Self {
        self.native_fixture_menu = enabled;
        self
    }

    pub(crate) fn with_badges(mut self, badges: Appearances) -> Self {
        self.badges = badges;
        self
    }
    fn menu_access(&self, paths: Option<&[PathBuf]>) -> MenuAccess {
        paths.map_or_else(MenuAccess::default, |paths| MenuAccess {
            open: !paths.is_empty()
                && paths
                    .iter()
                    .all(|path| self.fixture.open_target(path).is_ok()),
            properties: self.fixture.property_file(paths).is_ok(),
        })
    }
}
impl Host for PreviewHost {
    fn picker_root(&self) -> Option<&Path> {
        Some(&self.fixture.root)
    }
    fn allow_art_source(&self, path: &Path) -> Result<()> {
        if !self.fixture.validate(path)?.is_file() {
            return Err("请选择夹具内的图像文件".into());
        }
        Ok(())
    }
    fn decorate_art(&self, path: &Path, raster: &mut Raster) {
        shell::apply_known_badges(path, &self.wic, self.badges, raster);
    }
    fn organizer_identity(&self, path: &Path, ids: &mut Ids) -> organizer::ItemId {
        ids.identity(path, observe_file(path))
    }
    fn profile(&self, area: Area, dpi: u32) -> Result<Profile> {
        Ok(Profile::standalone(area, dpi))
    }
    fn background(&self, _: Area) -> Result<Background> {
        Ok(Background::matte())
    }
    fn item_paths(&self) -> Result<Vec<PathBuf>> {
        self.fixture.item_paths()
    }
    fn entries(&self, icons: i32, ids: &mut Ids) -> Result<Vec<Entry>> {
        self.item_paths()?
            .into_iter()
            .map(|path| {
                Ok(Entry {
                    id: ids.id(&path),
                    identity: self.organizer_identity(&path, ids),
                    folder: self.fixture.validate(&path)?.is_dir(),
                    name: shell::display_name(&path)?,
                    icon: shell::icon_with_appearance(&path, icons, &self.wic, self.badges)?,
                    native_position: None,
                    native_order: None,
                    path,
                })
            })
            .collect()
    }
    fn folder_icon(&self, path: &Path, size: i32) -> Result<Raster> {
        if !self.fixture.validate(path)?.is_dir() {
            return Err("夹具目录已改变".into());
        }
        shell::icon_with_appearance(path, size, &self.wic, self.badges)
    }
    fn menu(&self, window: HWND, paths: Option<&[PathBuf]>) -> Result<MenuContext> {
        let context = if let Some(paths) = paths {
            for path in paths {
                self.fixture.validate(path)?;
            }
            shell::item_menu(window, paths)
        } else {
            shell::background_menu(window)
        }?;
        Ok(MenuContext::Native(context))
    }
    fn menu_policy(&self, paths: Option<&[PathBuf]>) -> MenuPolicy {
        if self.native_fixture_menu
            && let Some(paths) = paths
        {
            MenuPolicy::NativeItems {
                can_rename: matches!(paths, [path] if self.fixture.validate(path).is_ok() && shell::can_rename_fixture(path)),
            }
        } else {
            MenuPolicy::Restricted(self.menu_access(paths))
        }
    }
    fn rename_item(
        &self,
        window: HWND,
        path: &Path,
        anchor: crate::shell::LabelAnchor,
    ) -> Result<Option<Rename>> {
        if !self.native_fixture_menu {
            return Err("预览不允许重命名".into());
        }
        self.fixture.validate(path)?;
        shell::rename_fixture(window, path, anchor)
    }
    fn properties(
        &self,
        window: HWND,
        paths: &[PathBuf],
        menu: &IContextMenu,
        command: PropertiesCommand,
        point: POINT,
    ) -> Result<()> {
        let _only_fixture_file = self.fixture.property_file(paths)?;
        command.invoke(window, menu, point)
    }
    fn open(&self, window: HWND, paths: &[PathBuf]) -> Result<()> {
        let targets = paths
            .iter()
            .map(|path| self.fixture.open_target(path))
            .collect::<Result<Vec<_>>>()?;
        for target in &targets {
            self.fixture.validate_tree(target)?;
        }
        for target in targets {
            let target = shell::wide(&target);
            let status = unsafe {
                ShellExecuteW(
                    Some(window),
                    w!("open"),
                    PCWSTR(target.as_ptr()),
                    None,
                    None,
                    SW_SHOWNORMAL,
                )
            };
            if status.0 as isize <= 32 {
                return Err(format!("Shell 打开失败（{}）", status.0 as isize).into());
            }
        }
        Ok(())
    }
    fn drag(&self, window: HWND, paths: &[PathBuf], folder: &Path) -> Result<FolderDrag> {
        for path in paths {
            self.fixture.validate_tree(path)?;
        }
        self.fixture.validate_tree(folder)?;
        if !self.fixture.validate(folder)?.is_dir()
            || paths.iter().any(|path| folder.starts_with(path))
        {
            return Err("夹具拖放目标不是独立的真实目录".into());
        }
        FolderDrag::new(window, paths, folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_rejects_hard_links_to_an_outside_sentinel() -> Result<()> {
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
        unsafe { OleInitialize(None)? };
        struct Ole;
        impl Drop for Ole {
            fn drop(&mut self) {
                unsafe { OleUninitialize() };
            }
        }
        let _ole = Ole;
        let fixture = Fixture::standalone()?;
        let clean = fixture.root.join("03 备忘.txt");
        let sentinel = fixture.root.with_extension("sentinel.json");
        let alias = fixture.root.join("alias.txt");
        let report_alias = fixture.root.with_extension("alias.json");
        let shortcut = fixture.root.join("shortcut.lnk");
        fs::write(&sentinel, b"outside preview")?;

        let make_shortcut = |target: &Path| -> Result<()> {
            let link: IShellLinkW =
                unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
            let path = shell::wide(target);
            unsafe {
                link.SetPath(PCWSTR(path.as_ptr()))?;
            }
            let persistence: IPersistFile = link.cast()?;
            let path = shell::wide(&shortcut);
            unsafe {
                persistence.Save(PCWSTR(path.as_ptr()), true)?;
            }
            Ok(())
        };
        make_shortcut(&clean)?;
        assert_eq!(fixture.open_target(&shortcut)?, clean);

        fs::hard_link(&sentinel, &alias)?;
        fs::hard_link(&sentinel, &report_alias)?;
        make_shortcut(&alias)?;
        assert!(fixture.open_target(&alias).is_err());
        assert!(fixture.open_target(&shortcut).is_err());
        assert!(fixture.validate_tree(&fixture.root).is_err());
        assert!(report_path(&report_alias).is_err());
        assert_eq!(fs::read(&sentinel)?, b"outside preview");

        fs::remove_file(report_alias)?;
        fs::remove_file(shortcut)?;
        fs::remove_file(alias)?;
        fs::remove_file(sentinel)?;
        Ok(())
    }

    #[test]
    fn properties_only_accepts_one_unaliased_fixture_document() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = output_ready()
            .unwrap()
            .join(format!("property-check-{}-{nonce}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let fixture = Fixture { root };
        let document = fixture.root.join("only-fixture.txt");
        let alias = fixture.root.join("alias.txt");
        fs::write(&document, "disposable sample").unwrap();
        assert!(
            fixture
                .property_file(std::slice::from_ref(&document))
                .is_ok()
        );
        assert!(fixture.property_file(&[]).is_err());
        assert!(
            fixture
                .property_file(&[document.clone(), document.clone()])
                .is_err()
        );
        assert!(
            fixture
                .property_file(std::slice::from_ref(&fixture.root))
                .is_err()
        );
        fs::hard_link(&document, &alias).unwrap();
        assert!(
            fixture
                .property_file(std::slice::from_ref(&document))
                .is_err()
        );
        assert!(fixture.property_file(std::slice::from_ref(&alias)).is_err());
        fs::remove_file(alias).unwrap();
        fs::remove_file(document).unwrap();
        fs::remove_dir(fixture.root).unwrap();
    }
}

#[cfg(test)]
mod destination_tests {
    use super::*;

    #[test]
    fn windows_aliases_cannot_overwrite_layout_or_enter_fixture() -> Result<()> {
        let base = output_ready()?;
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let layout = base.join(format!(
            "layout-destination-{}-{nonce}.json",
            std::process::id()
        ));
        let alias =
            layout.with_file_name(layout.file_name().unwrap().to_string_lossy().to_uppercase());
        let distinct = layout.with_extension("inspect.json");
        let fixture = base.join(format!(
            "fixture-destination-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&fixture)?;
        let data = br#"{"version":1,"layout":{"revision":7}}"#;
        fs::write(&layout, data)?;
        let ok = validate_layout_destination(&layout, Some(&distinct), &fixture);
        assert!(ok.is_ok(), "{ok:?}");
        assert!(validate_layout_destination(&layout, Some(&alias), &fixture).is_err());
        assert_eq!(fs::read(&layout)?, data);
        fs::hard_link(&layout, &distinct)?;
        assert!(validate_layout_destination(&layout, Some(&distinct), &fixture).is_err());
        assert_eq!(fs::read(&layout)?, data);
        fs::remove_file(&distinct)?;
        let fixture_alias = fixture.with_file_name(
            fixture
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_uppercase(),
        );
        assert!(
            validate_layout_destination(&fixture.join("save.json"), None, &fixture_alias).is_err()
        );
        fs::remove_file(layout)?;
        fs::remove_dir(fixture)?;
        Ok(())
    }
}
