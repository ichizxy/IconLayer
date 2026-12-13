//! Preview-only data and actions. The Window/Surface know no fixture paths.
use crate::{
    Result,
    badge_settings::Appearances,
    desktop::{Area, Background, NativeView, Profile, Raster},
    host::{Entry, Host, Ids, observe_file, shell_identity},
    shell::{self, FolderDrag, MenuAccess, MenuContext, MenuPolicy, PropertiesCommand, Rename},
};
use std::{
    fs,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
        process::CommandExt,
    },
    path::{Component, Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, POINT},
        Graphics::Imaging::*,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            GetFileInformationByHandle,
        },
        System::Com::*,
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{Interface, PCWSTR, w},
};

const MARKER: &str = ".self-draw-desktop-fixture";
const REPARSE_POINT: u32 = 0x400;
const OFFLINE: u32 = 0x1000;

fn output() -> PathBuf {
    Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test")
        .join("output")
        .join("self-draw-desktop")
}

fn reject_reparse(path: &Path) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_attributes() & (REPARSE_POINT | OFFLINE) != 0 {
        return Err(format!("夹具不允许重解析点或脱机路径：{}", path.display()).into());
    }
    Ok(metadata)
}

fn output_ready() -> Result<PathBuf> {
    let base = output();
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
        return Err("检查报告只可写入 test/output/self-draw-desktop 下的 JSON".into());
    }
    reject_reparse(parent)?;
    if path.exists() {
        reject_reparse(&path)?;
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
        let base = std::env::temp_dir();
        for part in base.ancestors() {
            reject_reparse(part)?;
        }
        let mut nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root = loop {
            let path = base.join(format!("desktop-drawing-{}-{nonce}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => nonce += 1,
                Err(e) => return Err(e.into()),
            }
        };
        fs::write(root.join("01 计划.txt"), "用于演示选择和收纳的样例。\r\n")?;
        fs::create_dir(root.join("02 资料"))?;
        fs::write(root.join("03 备忘.txt"), "这是可丢弃的样例。\r\n")?;
        fs::write(
            root.join("04 图标.ico"),
            include_bytes!("assets/organizer.ico"),
        )?;
        fs::write(
            root.join("05 项目清单.txt"),
            "整理项目不会移动真实桌面文件。\r\n",
        )?;
        fs::write(root.join(MARKER), b"self-draw-desktop-fixture-v1")?;
        Ok(Self { root })
    }

    pub fn prepare(path: Option<PathBuf>) -> Result<Self> {
        let base = output_ready()?;
        let root = if let Some(path) = path {
            absolute(&path)?
        } else {
            let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
            let name = format!("run-{}-{nonce}", std::process::id());
            let source = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
                .join("test/fixtures/self-draw-desktop/New-Fixture.ps1");
            // Use inbox Windows PowerShell, not PATH-resolved pwsh. The
            // helper runs only on startup; it never grabs foreground input.
            let mut system = [0u16; 512];
            let count = unsafe {
                windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
                    system.as_mut_ptr(),
                    system.len() as u32,
                )
            } as usize;
            if count == 0 || count >= system.len() {
                return Err("找不到 Windows 系统目录".into());
            }
            let powershell = PathBuf::from(std::ffi::OsString::from_wide(&system[..count]))
                .join("WindowsPowerShell/v1.0/powershell.exe");
            let script = Command::new(powershell)
                .args(["-NoProfile", "-NonInteractive", "-File"])
                .arg(source)
                .args(["-RunName", &name])
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .output()?;
            if !script.status.success() {
                return Err(format!(
                    "不能生成预览夹具：{}",
                    String::from_utf8_lossy(&script.stderr).trim()
                )
                .into());
            }
            base.join(name)
        };
        if root.parent() != Some(base.as_path()) || !reject_reparse(&root)?.is_dir() {
            return Err("预览只接受专用测试输出目录中的生成夹具".into());
        }
        let marker = root.join(MARKER);
        if !reject_reparse(&marker)?.is_file()
            || fs::read(&marker)? != b"self-draw-desktop-fixture-v1"
        {
            return Err("夹具标记无效；请使用 New-Fixture.ps1 创建新夹具".into());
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
        reject_reparse(&part)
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

    /// Diagnostic identity for owned, local fixtures only. Neither a path nor
    /// the prototype's usize render ID is stable under a rename.
    pub(crate) fn file_identity(&self, path: &Path) -> Result<organizer::ItemId> {
        self.validate(path)?;
        let file = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)? };
        if info.dwFileAttributes & (REPARSE_POINT | OFFLINE) != 0 {
            return Err("夹具项目不可读取身份".into());
        }
        Ok(organizer::ItemId::new(format!(
            "fixture:{:08x}:{:08x}{:08x}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow,
        )))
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
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .open(path)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)?;
        }
        if info.nNumberOfLinks != 1 || info.dwFileAttributes & (REPARSE_POINT | OFFLINE) != 0 {
            return Err("样例属性不支持硬链接或重解析点".into());
        }
        Ok(file)
    }
}

pub(crate) struct PreviewHost {
    fixture: Fixture,
    native: Option<NativeView>,
    wic: IWICImagingFactory,
    matte: bool,
    native_fixture_menu: bool,
    badges: Appearances,
}
impl PreviewHost {
    pub fn new(fixture: Fixture, matte: bool) -> Result<Self> {
        Ok(Self {
            fixture,
            native: Some(NativeView::connect()?),
            wic: unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? },
            matte,
            native_fixture_menu: false,
            badges: Appearances::default(),
        })
    }

    pub(crate) fn standalone(fixture: Fixture) -> Result<Self> {
        Ok(Self {
            fixture,
            native: None,
            wic: unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? },
            matte: true,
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
        if self.native.is_none() {
            ids.identity(path, observe_file(path))
        } else {
            shell_identity(path)
        }
    }
    fn profile(&self, area: Area, dpi: u32) -> Result<Profile> {
        self.native.as_ref().map_or_else(
            || Ok(Profile::standalone(area, dpi)),
            |native| native.profile(area, dpi),
        )
    }
    fn background(&self, area: Area) -> Result<Background> {
        if self.matte {
            Ok(Background::matte())
        } else {
            Background::read(area, &self.wic)
        }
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
                    external: None,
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
    fn menu_access(&self, paths: Option<&[PathBuf]>) -> MenuAccess {
        paths.map_or_else(MenuAccess::default, |paths| MenuAccess {
            open: !paths.is_empty()
                && paths
                    .iter()
                    .all(|path| self.fixture.open_target(path).is_ok()),
            properties: self.fixture.property_file(paths).is_ok(),
        })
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
    fn rename_item(&self, window: HWND, path: &Path, anchor: crate::shell::LabelAnchor) -> Result<Option<Rename>> {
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
