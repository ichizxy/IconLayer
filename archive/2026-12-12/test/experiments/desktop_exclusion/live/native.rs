use super::*;
use windows::{
    Win32::{
        System::{Com::*, Variant::VARIANT},
        UI::Shell::{Common::ITEMIDLIST, *},
    },
    core::{Interface, PCWSTR},
};

pub struct Native {
    pub view: IFolderView2,
    pub root: HWND,
    pub list: HWND,
    pub spacing: POINT,
    pub flags: u32,
    pub explorer_pid: u32,
    pub grid_origin: POINT,
    allowed: std::cell::RefCell<std::collections::BTreeSet<String>>,
    cached: std::cell::RefCell<BTreeMap<String, crate::host::Pidl>>,
}
pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn name(folder: &IShellFolder, pidl: *const ITEMIDLIST) -> Result<String> {
    unsafe {
        let item: IShellItem = SHCreateItemWithParent(None, folder, pidl)?;
        let text = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?;
        let value = text.to_string();
        CoTaskMemFree(Some(text.0.cast()));
        Ok(value?)
    }
}
impl Native {
    pub fn connect() -> Result<Self> {
        unsafe {
            let windows: IShellWindows =
                CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
            let empty = VARIANT::default();
            let dispatch =
                windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut 0, SWFO_NEEDDISPATCH)?;
            let provider: IServiceProvider = dispatch.cast()?;
            let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
            let shell = browser.QueryActiveShellView()?;
            let defview = shell.GetWindow()?;
            let list = FindWindowExW(
                Some(defview),
                None,
                windows::core::w!("SysListView32"),
                None,
            )?;
            let root = GetParent(defview)?;
            let mut explorer_pid = 0;
            GetWindowThreadProcessId(GetShellWindow(), Some(&mut explorer_pid));
            for window in [root, defview, list] {
                let mut pid = 0;
                GetWindowThreadProcessId(window, Some(&mut pid));
                if pid == 0 || pid != explorer_pid || pid == std::process::id() {
                    return Err("Not the actual Explorer desktop".into());
                }
            }
            if !IsWindowVisible(list).as_bool() {
                return Err("Desktop icons are hidden; keep their current setting and stop".into());
            }
            let view: IFolderView2 = shell.cast()?;
            let flags = view.GetCurrentFolderFlags()?;
            if flags & FWF_AUTOARRANGE.0 as u32 != 0 {
                return Err(
                    "Desktop auto-arrange is enabled; experiment will not change that setting"
                        .into(),
                );
            }
            let mut spacing = POINT::default();
            view.GetSpacing(&mut spacing)?;
            let mut grid_origin = POINT::default();
            if view.ItemCount(SVGIO_ALLVIEW)? > 0 {
                let item = crate::host::Pidl(view.Item(0)?);
                let p = view.GetItemPosition(item.0)?;
                grid_origin = POINT {
                    x: p.x.rem_euclid(spacing.x.max(1)),
                    y: p.y.rem_euclid(spacing.y.max(1)),
                };
            }
            Ok(Self {
                view,
                root,
                list,
                spacing,
                flags,
                explorer_pid,
                grid_origin,
                allowed: Default::default(),
                cached: Default::default(),
            })
        }
    }
    pub fn snap_up(&self, p: POINT) -> POINT {
        if self.flags & FWF_SNAPTOGRID.0 as u32 == 0 {
            return p;
        }
        let sx = self.spacing.x.max(1);
        let sy = self.spacing.y.max(1);
        POINT {
            x: self.grid_origin.x + (p.x - self.grid_origin.x + sx - 1).div_euclid(sx) * sx,
            y: self.grid_origin.y + (p.y - self.grid_origin.y + sy - 1).div_euclid(sy) * sy,
        }
    }
    pub fn snap_frame(&self, rect: RECT, home: RECT, work: RECT) -> RECT {
        if self.flags & FWF_SNAPTOGRID.0 as u32 == 0 {
            return rect;
        }
        let sx = self.spacing.x.max(1);
        let sy = self.spacing.y.max(1);
        let step = |value: i32, origin: i32, spacing: i32, min: i32, max: i32| {
            let lower = (min - origin + spacing - 1).div_euclid(spacing);
            let upper = (max - origin).div_euclid(spacing);
            (((value - origin) as f64 / spacing as f64).round() as i32).clamp(lower, upper)
                * spacing
        };
        let dx = step(
            rect.left,
            home.left,
            sx,
            work.left,
            work.right - (rect.right - rect.left),
        );
        let dy = step(
            rect.top,
            home.top,
            sy,
            work.top,
            work.bottom - (rect.bottom - rect.top),
        );
        RECT {
            left: home.left + dx,
            top: home.top + dy,
            right: home.left + dx + rect.right - rect.left,
            bottom: home.top + dy + rect.bottom - rect.top,
        }
    }
    pub fn positions(&self) -> Result<BTreeMap<String, [i32; 2]>> {
        unsafe {
            let folder: IShellFolder = self.view.GetFolder()?;
            let mut result = BTreeMap::new();
            let mut cached = BTreeMap::new();
            for i in 0..self.view.ItemCount(SVGIO_ALLVIEW)? {
                let pidl = crate::host::Pidl(self.view.Item(i)?);
                let point = self.view.GetItemPosition(pidl.0)?;
                let name = name(&folder, pidl.0)?;
                result.insert(name.clone(), [point.x, point.y]);
                cached.insert(name, pidl);
            }
            *self.cached.borrow_mut() = cached;
            Ok(result)
        }
    }
    pub fn allow_members<'a>(&self, names: impl Iterator<Item = &'a String>) {
        self.allowed.borrow_mut().extend(names.cloned());
    }
    pub fn probe_free_position(&self, path: &str, point: POINT) -> Result<bool> {
        // One disposable item only. Use the scalar 16-bit message; never pass
        // a local POINT pointer across the Explorer process boundary.
        if !self.allowed.borrow().contains(path)
            || !Path::new(path)
                .file_name()
                .is_some_and(|v| v.to_string_lossy().starts_with("原生围栏试验-"))
            || i16::try_from(point.x).is_err()
            || i16::try_from(point.y).is_err()
        {
            return Err("Free-position probe refused target".into());
        }
        unsafe {
            let folder: IShellFolder = self.view.GetFolder()?;
            for index in 0..self.view.ItemCount(SVGIO_ALLVIEW)? {
                let pidl = crate::host::Pidl(self.view.Item(index)?);
                if name(&folder, pidl.0)? != path {
                    continue;
                }
                let mut result = 0;
                let packed = (point.x as u16 as u32) | ((point.y as u16 as u32) << 16);
                let sent = windows_sys::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW(
                    self.list.0,
                    windows_sys::Win32::UI::Controls::LVM_SETITEMPOSITION,
                    index as usize,
                    packed as isize,
                    windows_sys::Win32::UI::WindowsAndMessaging::SMTO_ABORTIFHUNG,
                    500,
                    &mut result,
                );
                return Ok(sent != 0 && result != 0);
            }
        }
        Err("Free-position fixture disappeared".into())
    }
    pub fn position(&self, placements: &[(String, POINT)]) -> Result<()> {
        if placements.is_empty() {
            return Ok(());
        }
        if placements
            .iter()
            .any(|(path, _)| !self.allowed.borrow().contains(path))
        {
            return Err("Refusing to reposition an item that was not enrolled".into());
        }
        unsafe {
            let cached = self.cached.borrow();
            let mut pointers = Vec::new();
            let mut points = Vec::new();
            for (name, point) in placements {
                let pidl = cached.get(name).ok_or("Desktop member disappeared")?;
                pointers.push(pidl.0.cast_const());
                points.push(*point);
            }
            self.view.SelectAndPositionItems(
                pointers.len() as u32,
                pointers.as_ptr(),
                Some(points.as_ptr()),
                SVSI_POSITIONITEM.0 as u32,
            )?;
        }
        Ok(())
    }
    pub fn to_list(&self, mut point: POINT) -> Result<POINT> {
        unsafe {
            if !ClientToScreen(self.root, &mut point).as_bool()
                || !ScreenToClient(self.list, &mut point).as_bool()
            {
                return Err(windows::core::Error::from_thread().into());
            }
        }
        Ok(point)
    }
    pub fn primary_work(&self) -> Result<RECT> {
        unsafe {
            let mut work = RECT::default();
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut work as *mut RECT).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
            let mut a = POINT {
                x: work.left,
                y: work.top,
            };
            let mut b = POINT {
                x: work.right,
                y: work.bottom,
            };
            if !ScreenToClient(self.root, &mut a).as_bool()
                || !ScreenToClient(self.root, &mut b).as_bool()
            {
                return Err("Work-area conversion failed".into());
            }
            Ok(RECT {
                left: a.x,
                top: a.y,
                right: b.x,
                bottom: b.y,
            })
        }
    }
}

pub fn desktop_path() -> Result<PathBuf> {
    unsafe {
        let text = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
        let value = text.to_string();
        CoTaskMemFree(Some(text.0.cast()));
        Ok(PathBuf::from(value?))
    }
}
pub fn make_link(target: &Path, path: &Path) -> Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let target = wide(&target.to_string_lossy().replace('/', "\\"));
        link.SetPath(PCWSTR(target.as_ptr()))?;
        link.SetDescription(windows::core::w!(
            "临时原生围栏试验；退出实验后清理此快捷方式"
        ))?;
        let path = wide(&path.to_string_lossy().replace('/', "\\"));
        link.cast::<IPersistFile>()?
            .Save(PCWSTR(path.as_ptr()), true)?;
    }
    Ok(())
}
pub fn notify(path: &Path, deleted: bool) {
    let path = wide(&path.to_string_lossy().replace('/', "\\"));
    unsafe {
        SHChangeNotify(
            if deleted { SHCNE_DELETE } else { SHCNE_CREATE },
            SHCNF_PATHW,
            Some(path.as_ptr().cast()),
            None,
        );
    }
}
