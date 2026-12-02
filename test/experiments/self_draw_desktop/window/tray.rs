//! Notification area controls for the application entry only.
use crate::Result;
use std::mem::size_of;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, POINT, WPARAM},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

const ART: &[u8] = include_bytes!("../assets/organizer.ico");
pub(crate) const MESSAGE: u32 = WM_APP + 0x51;
pub(crate) const ICON_ID: u32 = 1;
const RESTORE_ID: usize = 1;
const SETTINGS_ID: usize = 2;
const NEW_BOX_ID: usize = 3;
const FREE_ID: usize = 4;
const GRID_ID: usize = 5;
const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrayAction {
    NewBox,
    SetPlacement(organizer::DesktopPlacementMode),
    OpenSettings,
    RestoreAndExit,
    Unavailable,
}

struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

pub(crate) struct AppIcons {
    large: Icon,
    small: Icon,
}
impl AppIcons {
    pub(crate) fn new() -> Result<Self> {
        Ok(Self {
            large: make_icon(system_icon_edge(SM_CXICON, 32))?,
            small: make_icon(system_icon_edge(SM_CXSMICON, 16))?,
        })
    }
    pub(crate) fn large(&self) -> HICON {
        self.large.0
    }
    pub(crate) fn small(&self) -> HICON {
        self.small.0
    }
}

fn system_icon_edge(index: SYSTEM_METRICS_INDEX, default: i32) -> i32 {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
    // Explorer's notification area is on the primary taskbar.
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let metric = unsafe { GetSystemMetricsForDpi(index.0, dpi) };
    if metric > 0 { metric } else { default }
}

fn frame(edge: i32) -> Option<&'static [u8]> {
    let count = usize::from(u16::from_le_bytes(ART.get(4..6)?.try_into().ok()?));
    let choice = ART
        .get(6..6 + 16 * count)?
        .chunks_exact(16)
        .min_by_key(|entry| {
            let size = if entry[0] == 0 {
                256
            } else {
                i32::from(entry[0])
            };
            (size < edge, size.abs_diff(edge))
        })?;
    let count = u32::from_le_bytes(choice[8..12].try_into().ok()?) as usize;
    let offset = u32::from_le_bytes(choice[12..16].try_into().ok()?) as usize;
    ART.get(offset..offset.checked_add(count)?)
}

fn make_icon(edge: i32) -> Result<Icon> {
    let frame = frame(edge).ok_or("应用图标资源不完整")?;
    // CreateIconFromResourceEx requires a DWORD-aligned resource even though
    // the original ICO directory and the individual offsets are not aligned.
    let mut storage = vec![0u32; frame.len().div_ceil(4)];
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(storage.as_mut_ptr().cast::<u8>(), frame.len()) };
    bytes.copy_from_slice(frame);
    Ok(Icon(unsafe {
        CreateIconFromResourceEx(bytes, true, 0x0003_0000, edge, edge, LR_DEFAULTCOLOR)?
    }))
}

pub(crate) struct Tray {
    data: NOTIFYICONDATAW,
    icon: Icon,
    taskbar_created: u32,
    ready: bool,
}
impl Tray {
    pub(crate) fn add(owner: HWND, _instance: HINSTANCE, icons: &AppIcons) -> Result<Self> {
        let icon = Icon(unsafe { CopyIcon(icons.small())? });
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        if taskbar_created == 0 {
            return Err("无法注册任务栏重建通知".into());
        }
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: owner,
            uID: ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: MESSAGE,
            hIcon: icon.0,
            ..Default::default()
        };
        for (dest, word) in data.szTip.iter_mut().zip("桌面绘制".encode_utf16()) {
            *dest = word;
        }
        let mut tray = Self {
            data,
            icon,
            taskbar_created,
            ready: false,
        };
        tray.ready = install(&mut tray.data, notify);
        if tray.ready {
            Ok(tray)
        } else {
            Err("无法注册桌面绘制的托盘入口".into())
        }
    }

    pub(crate) fn taskbar_created(&self) -> u32 {
        self.taskbar_created
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.ready
    }

    pub(crate) fn handle(
        &mut self,
        message: u32,
        _: WPARAM,
        event: LPARAM,
        mode: organizer::DesktopPlacementMode,
    ) -> Option<TrayAction> {
        if message == self.taskbar_created() {
            self.remove();
            // Explorer also broadcasts when primary DPI changes. Load the
            // correct physical asset instead of stretching the old tray icon.
            let Ok(icon) = make_icon(system_icon_edge(SM_CXSMICON, 16)) else {
                return Some(TrayAction::Unavailable);
            };
            self.data.hIcon = icon.0;
            self.icon = icon;
            self.ready = install(&mut self.data, notify);
            return (!self.is_ready()).then_some(TrayAction::Unavailable);
        }
        if message == MESSAGE && self.is_ready() && invokes_menu(event) {
            return self.menu(mode);
        }
        None
    }

    pub(crate) fn remove(&mut self) {
        if std::mem::take(&mut self.ready) {
            notify(NIM_DELETE, &self.data);
        }
    }

    fn menu(&self, mode: organizer::DesktopPlacementMode) -> Option<TrayAction> {
        let id = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.data.hWnd,
            uID: ICON_ID,
            ..Default::default()
        };
        unsafe {
            let menu = Popup(CreatePopupMenu().ok()?);
            populate_menu(menu.0).ok()?;
            add_placement_menu(menu.0, mode).ok()?;
            let anchor = Shell_NotifyIconGetRect(&id).ok();
            let anchor = anchor.map(|rect| TPMPARAMS {
                cbSize: size_of::<TPMPARAMS>() as u32,
                rcExclude: rect,
            });
            let mut point = POINT::default();
            if let Some(bounds) = &anchor {
                point.x = (bounds.rcExclude.left + bounds.rcExclude.right) / 2;
                point.y = bounds.rcExclude.top;
            } else {
                GetCursorPos(&mut point).ok()?;
            }
            let owner = self.data.hWnd;
            let _ = SetForegroundWindow(owner);
            let choice = TrackPopupMenuEx(
                menu.0,
                (TPM_RETURNCMD
                    | TPM_NONOTIFY
                    | TPM_RIGHTBUTTON
                    | TPM_BOTTOMALIGN
                    | TPM_CENTERALIGN)
                    .0,
                point.x,
                point.y,
                owner,
                anchor.as_ref().map(std::ptr::from_ref),
            )
            .0;
            // TrackPopupMenu's notification-area contract requires a posted
            // message when the menu closes. Escape does not take an action.
            let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
            let action = menu_action(choice);
            if action.is_none() {
                notify(NIM_SETFOCUS, &self.data);
            }
            action
        }
    }
}

fn add_placement_menu(menu: HMENU, mode: organizer::DesktopPlacementMode) -> Result<()> {
    use organizer::DesktopPlacementMode::{Free, Grid};
    unsafe {
        let placement = Popup(CreatePopupMenu()?);
        for (id, label, value) in [
            (FREE_ID, w!("任意位置"), Free),
            (GRID_ID, w!("对齐网格"), Grid),
        ] {
            let check = if value == mode {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            AppendMenuW(placement.0, MF_STRING | check, id, label)?;
        }
        InsertMenuW(
            menu,
            1,
            MF_BYPOSITION | MF_POPUP,
            placement.0.0 as usize,
            w!("桌面摆放"),
        )?;
        std::mem::forget(placement); // Owned by the parent menu after insert.
    }
    Ok(())
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
    }
}

struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

fn invokes_menu(event: LPARAM) -> bool {
    let event = event.0 as u32;
    event >> 16 == ICON_ID && matches!(event & 0xffff, NIN_SELECT | KEY_SELECT | WM_CONTEXTMENU)
}

pub(super) fn populate_menu(menu: HMENU) -> Result<()> {
    unsafe {
        AppendMenuW(menu, MF_STRING, NEW_BOX_ID, w!("新建盒子…"))?;
        AppendMenuW(menu, MF_STRING, SETTINGS_ID, w!("设置"))?;
        AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
        AppendMenuW(menu, MF_STRING, RESTORE_ID, w!("恢复原生桌面并退出"))?;
    }
    Ok(())
}

pub(super) fn menu_action(choice: i32) -> Option<TrayAction> {
    match choice as usize {
        SETTINGS_ID => Some(TrayAction::OpenSettings),
        NEW_BOX_ID => Some(TrayAction::NewBox),
        FREE_ID => Some(TrayAction::SetPlacement(
            organizer::DesktopPlacementMode::Free,
        )),
        GRID_ID => Some(TrayAction::SetPlacement(
            organizer::DesktopPlacementMode::Grid,
        )),
        RESTORE_ID => Some(TrayAction::RestoreAndExit),
        _ => None,
    }
}

fn notify(message: NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) -> bool {
    unsafe { Shell_NotifyIconW(message, data).as_bool() }
}

fn install(
    data: &mut NOTIFYICONDATAW,
    mut notify: impl FnMut(NOTIFY_ICON_MESSAGE, &NOTIFYICONDATAW) -> bool,
) -> bool {
    if !notify(NIM_ADD, data) {
        return false;
    }
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    if notify(NIM_SETVERSION, data) {
        return true;
    }
    notify(NIM_DELETE, data);
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW};

    #[test]
    fn windows_decodes_the_eight_embedded_physical_icon_sizes() -> Result<()> {
        for edge in [16, 20, 24, 32, 40, 48, 64, 256] {
            let icon = make_icon(edge)?;
            unsafe {
                let mut info = ICONINFO::default();
                GetIconInfo(icon.0, &mut info)?;
                let mut bitmap = BITMAP::default();
                let read = GetObjectW(
                    info.hbmColor.into(),
                    size_of::<BITMAP>() as i32,
                    Some(std::ptr::from_mut(&mut bitmap).cast()),
                );
                let _ = DeleteObject(info.hbmColor.into());
                let _ = DeleteObject(info.hbmMask.into());
                assert_eq!(read as usize, size_of::<BITMAP>());
                assert_eq!((bitmap.bmWidth, bitmap.bmHeight), (edge, edge));
                assert_eq!(bitmap.bmBitsPixel, 32);
            }
        }
        Ok(())
    }

    #[test]
    fn menu_ignores_duplicates_esc_and_foreign_icon_ids() {
        let event = |id: u32, kind: u32| LPARAM(((id << 16) | kind) as isize);
        for kind in [WM_CONTEXTMENU, NIN_SELECT, KEY_SELECT] {
            assert!(invokes_menu(event(ICON_ID, kind)));
            assert!(!invokes_menu(event(ICON_ID + 1, kind)));
        }
        for kind in [WM_LBUTTONUP, WM_RBUTTONUP, WM_LBUTTONDBLCLK, WM_KEYDOWN] {
            assert!(!invokes_menu(event(ICON_ID, kind)));
        }
        assert_eq!(menu_action(0), None);
        assert_eq!(menu_action(2), Some(TrayAction::OpenSettings));
        assert_eq!(menu_action(3), Some(TrayAction::NewBox));
        assert_eq!(menu_action(7), None);
        assert_eq!(menu_action(1), Some(TrayAction::RestoreAndExit));
    }

    #[test]
    fn real_placement_menu_checks_only_the_saved_mode() -> Result<()> {
        use organizer::DesktopPlacementMode::{Free, Grid};
        let mut observed = Vec::new();
        for mode in [Grid, Free] {
            let main = Popup(unsafe { CreatePopupMenu()? });
            populate_menu(main.0)?;
            add_placement_menu(main.0, mode)?;
            let submenu = unsafe { GetSubMenu(main.0, 1) };
            assert!(!submenu.is_invalid());
            let title = |menu, index| {
                let mut buffer = [0; 32];
                let len = unsafe { GetMenuStringW(menu, index, Some(&mut buffer), MF_BYPOSITION) };
                String::from_utf16_lossy(&buffer[..len.max(0) as usize])
            };
            assert_eq!(title(main.0, 1), "桌面摆放");
            let mut rows = Vec::new();
            for (index, id, entry, label) in [
                (0, FREE_ID, Free, "任意位置"),
                (1, GRID_ID, Grid, "对齐网格"),
            ] {
                let actual = unsafe { GetMenuItemID(submenu, index) };
                assert_eq!(actual as usize, id);
                assert_eq!(title(submenu, index as u32), label);
                let checked =
                    unsafe { GetMenuState(submenu, actual, MF_BYCOMMAND) } & MF_CHECKED.0 != 0;
                assert_eq!(checked, entry == mode);
                assert_eq!(
                    menu_action(actual as i32),
                    Some(TrayAction::SetPlacement(entry))
                );
                rows.push(serde_json::json!({"label":label,"checked":checked}));
            }
            observed.push(serde_json::json!({"mode":mode,"heading":"桌面摆放","rows":rows}));
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let root = std::path::Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
            .join("test/output/self-draw-desktop")
            .join(format!(
                "desktop-placement-tray-{}-{stamp}",
                std::process::id()
            ));
        std::fs::create_dir_all(&root)?;
        let report = root.join("result.json");
        std::fs::write(
            &report,
            serde_json::to_vec_pretty(
                &serde_json::json!({"native_hmenu":true,"registered_tray_icon":false,"observed":observed}),
            )?,
        )?;
        println!("{}", report.display());
        Ok(())
    }

    #[test]
    fn install_arranges_ready_or_deletes_the_partial_shell_entry() {
        for (add, version, expected) in [
            (true, true, &[NIM_ADD, NIM_SETVERSION][..]),
            (false, true, &[NIM_ADD][..]),
            (true, false, &[NIM_ADD, NIM_SETVERSION, NIM_DELETE][..]),
        ] {
            let mut data = NOTIFYICONDATAW::default();
            let mut seen = Vec::new();
            let ok = install(&mut data, |message, data| {
                seen.push(message);
                match message {
                    NIM_ADD => add,
                    NIM_SETVERSION => {
                        assert_eq!(unsafe { data.Anonymous.uVersion }, NOTIFYICON_VERSION_4);
                        version
                    }
                    NIM_DELETE => true,
                    _ => unreachable!(),
                }
            });
            assert_eq!(seen, expected);
            assert_eq!(ok, add && version);
        }
    }
}
