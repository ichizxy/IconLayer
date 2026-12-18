//! Probe A and explicit desktop diagnostics. No replay or InvokeCommand.
mod targets;
mod watch;
use crate::{AppResult, shell};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            Com::{CoTaskMemFree, IDispatch},
            Variant::VARIANT,
        },
        UI::{Accessibility::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{Interface, Result as WinResult, w},
};

fn record<T>(step: &str, result: WinResult<T>) -> Option<T> {
    match result {
        Ok(value) => {
            println!(r#"{{"step":"{step}","hr":"SUCCEEDED"}}"#);
            Some(value)
        }
        Err(e) => {
            println!(r#"{{"step":"{step}","hr":"0x{:08X}"}}"#, e.code().0);
            None
        }
    }
}

fn window(label: &str, hwnd: HWND) {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    println!(r#"{{"window":"{label}","pid":{pid},"tid":{tid},"visible":{visible}}}"#);
}

fn menu(view: &IShellView, background: bool) {
    let (label, kind) = if background {
        ("background.IContextMenu", SVGIO_BACKGROUND)
    } else {
        ("selection.IContextMenu", SVGIO_SELECTION)
    };
    record(label, unsafe { view.GetItemObject::<IContextMenu>(kind) });
}

fn automation(view: &IShellView) -> Option<IShellFolderViewDual> {
    let dispatch = record("background.IDispatch", unsafe {
        view.GetItemObject::<IDispatch>(SVGIO_BACKGROUND)
    })?;
    record("IShellFolderViewDual", dispatch.cast())
}

pub(super) fn local(view: &IShellView, background: bool) {
    if let Some(hwnd) = record("local.GetWindow", unsafe { view.GetWindow() }) {
        window("local", hwnd);
    }
    menu(view, background);
    automation(view);
}

pub(super) fn run() -> AppResult<()> {
    verify!(super::isolated());
    println!(
        r#"{{"source":"local_browser","host":"private_sta","presentation":"none","probe_calls":0}}"#
    );
    super::shell_view::measure_interfaces()?;
    println!(r#"{{"result":"fixture_verified","delegation":"untested"}}"#);
    Ok(())
}

// Compare in-memory child PIDLs, never names or enumeration indices.
struct Snapshot {
    empty_confirmed: bool,
    positions: BTreeMap<Vec<u8>, (i32, i32)>,
    selection: Vec<Vec<u8>>,
    state: (i32, i32, u32, Vec<SORTCOLUMN>),
    list_visible: bool,
    foreground: HWND,
    focus: HWND,
}

fn explicit_selection(view: &IShellView, folder: &IFolderView2, enumerated: usize) -> bool {
    unsafe {
        let mut ptr = std::ptr::null_mut();
        let hr = (folder.vtable().GetSelection)(folder.as_raw(), false.into(), &mut ptr);
        let selected = if hr == S_OK && !ptr.is_null() {
            record(
                "selection.array_count",
                IShellItemArray::from_raw(ptr).GetCount(),
            )
        } else if ptr.is_null() && (hr == S_FALSE || hr == ERROR_NOT_FOUND.to_hresult()) {
            // Some views report NOT_FOUND for empty. Never rely on it alone.
            Some(0)
        } else {
            None
        };
        let dual = automation(view).and_then(|d| {
            record(
                "SelectedItems",
                d.SelectedItems().and_then(|items| items.Count()),
            )
        });
        let confirmed = selected == Some(0) && dual == Some(0) && enumerated == 0;
        println!(
            r#"{{"get_selection_false_hr":"0x{:08X}","explicit_count":{},"automation_count":{},"enumerated_count":{enumerated},"empty_confirmed":{confirmed}}}"#,
            hr.0,
            selected.map_or("null".into(), |n| n.to_string()),
            dual.map_or("null".into(), |n| n.to_string())
        );
        confirmed
    }
}

fn snapshot(view: &IShellView) -> WinResult<Snapshot> {
    unsafe {
        let hwnd = view.GetWindow()?;
        let list = FindWindowExW(Some(hwnd), None, w!("SysListView32"), None)?;
        window("view", hwnd);
        window("icons", list);
        let folder: IFolderView2 = view.cast()?;
        let mut positions = BTreeMap::new();
        let mut selection = Vec::new();
        for kind in [SVGIO_ALLVIEW, SVGIO_SELECTION] {
            let count = folder.ItemCount(kind)?;
            if count == 0 {
                continue;
            }
            let ids: IEnumIDList = folder.Items(kind)?;
            for _ in 0..count {
                let mut child = [std::ptr::null_mut()];
                ids.Next(&mut child, None).ok()?;
                let id = child[0];
                if id.is_null() {
                    return Err(E_FAIL.into());
                }
                let key = std::slice::from_raw_parts(id.cast::<u8>(), ILGetSize(Some(id)) as usize)
                    .to_vec();
                let pos = (kind == SVGIO_ALLVIEW).then(|| folder.GetItemPosition(id));
                CoTaskMemFree(Some(id.cast()));
                if let Some(pos) = pos {
                    let p = pos?;
                    if positions.insert(key, (p.x, p.y)).is_some() {
                        return Err(E_FAIL.into());
                    }
                } else {
                    selection.push(key);
                }
            }
        }
        selection.sort();
        let mut mode = FOLDERVIEWMODE::default();
        let mut size = 0;
        folder.GetViewModeAndIconSize(&mut mode, &mut size)?;
        let count = folder.GetSortColumnCount()?;
        if !(0..=64).contains(&count) {
            return Err(E_FAIL.into());
        }
        let mut sort = vec![SORTCOLUMN::default(); count as usize];
        if count > 0 {
            folder.GetSortColumns(&mut sort)?;
        }
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(0, &mut gui)?;
        let flags = folder.GetCurrentFolderFlags()?;
        let auto = flags & FWF_AUTOARRANGE.0 as u32 != 0;
        let empty_confirmed = explicit_selection(view, &folder, selection.len());
        println!(
            r#"{{"items":{},"selection":{},"auto_arrange":{auto},"mode":{},"size":{size},"sort_count":{count}}}"#,
            positions.len(),
            selection.len(),
            mode.0
        );
        Ok(Snapshot {
            empty_confirmed,
            positions,
            selection,
            state: (mode.0, size, flags, sort),
            list_visible: IsWindowVisible(list).as_bool(),
            foreground: GetForegroundWindow(),
            focus: gui.hwndFocus,
        })
    }
}

unsafe extern "system" fn event(
    _: HWINEVENTHOOK,
    kind: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    tid: u32,
    _: u32,
) {
    if matches!(kind, EVENT_SYSTEM_MENUPOPUPSTART | EVENT_SYSTEM_DIALOGSTART) {
        println!(r#"{{"event":{kind},"event_tid":{tid}}}"#);
        window(
            if kind == EVENT_SYSTEM_MENUPOPUPSTART {
                "popup_candidate"
            } else {
                "dialog_candidate"
            },
            hwnd,
        );
    }
}

fn popup(dual: &IShellFolderViewDual, view: &IShellView, before: &Snapshot) -> AppResult<()> {
    use std::{
        fs::File,
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    };
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_READ};
    verify!(before.empty_confirmed && before.state.2 & FWF_AUTOARRANGE.0 as u32 == 0);
    let nonce = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|_| "A: nonce")?;
    let sample = format!("IconLayer-A-{nonce:?}.txt");
    let path = std::path::PathBuf::from(shell::desktop_directory(false).map_err(|_| "A: desktop")?)
        .join(&sample);
    // Never adopt a pre-existing file. Kernel cleanup is tied to this object,
    // not to the pathname, including if the worker dies during the COM call.
    let _lease = File::options()
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
        .open(&path)
        .map_err(|_| "A: 临时样本创建失败")?;
    unsafe {
        let folder = record("Folder", dual.Folder()).ok_or("A: Folder")?;
        let item =
            record("ParseName", folder.ParseName(&sample.as_str().into())).ok_or("A: ParseName")?;
        let actual = record("Path", item.Path()).ok_or("A: Path")?;
        verify!(path.as_os_str().encode_wide().eq(actual.iter().copied()));
        let ready = record("ready", snapshot(view)).ok_or("A: ready")?;
        verify!(
            ready.empty_confirmed
                && ready.state == before.state
                && before
                    .positions
                    .iter()
                    .all(|(id, p)| ready.positions.get(id) == Some(p))
        );
        let hook = SetWinEventHook(
            EVENT_SYSTEM_MENUPOPUPSTART,
            EVENT_SYSTEM_DIALOGSTART,
            None,
            Some(event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        verify!(!hook.is_invalid());
        let result = dual.PopupItemMenu(&item, &VARIANT::from(240i32), &VARIANT::from(240i32));
        // Drain out-of-context notifications queued during the synchronous RPC.
        let start = Instant::now();
        let mut msg = MSG::default();
        while start.elapsed() < Duration::from_secs(2) {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            std::thread::sleep(Duration::from_millis(10));
        }
        let released = UnhookWinEvent(hook).as_bool();
        if let Some(command) = record("PopupItemMenu", result) {
            println!(r#"{{"returned_text":{}}}"#, !command.is_empty());
        } else {
            return Err("A: 委托结果不明，不重试".into());
        }
        verify!(released);
    }
    Ok(())
}

pub(super) fn dedicated() -> AppResult<()> {
    if !crate::storage::personal()
        || std::env::var("ICON_LAYER_A_CONFIRM").as_deref() != Ok("AUTHORIZED_REAL_DESKTOP")
    {
        return Err("A: 拒绝访问，需单独授权真实桌面".into());
    }
    let action = std::env::var("ICON_LAYER_A_CASE").map_err(|_| "A: 需指定实验")?;
    verify!(matches!(
        action.as_str(),
        "observe" | "popup" | "restart" | "targets" | "watch"
    ));
    println!(
        r#"{{"source":"desktop_view","case":"{action}","probe_invoke_calls":0,"explorer_calls":"unknown","result":"unknown"}}"#
    );
    let view = record("desktop_view", shell::desktop_view()).ok_or("A: desktop_view")?;
    let before = record("before", snapshot(&view));
    if !matches!(action.as_str(), "watch" | "targets") {
        menu(&view, true);
        menu(&view, false);
        if action != "popup" {
            automation(&view);
        }
    }
    let result = match action.as_str() {
        "targets" => {
            let result = targets::run(&view, before.as_ref().ok_or("B: before")?);
            std::thread::sleep(Duration::from_secs(2));
            result
        }
        "watch" => {
            before.as_ref().ok_or("watch: before")?;
            watch::run(&view)
        }
        "popup" => {
            let result = popup(
                &automation(&view).ok_or("A: automation")?,
                &view,
                before.as_ref().ok_or("A: before")?,
            );
            std::thread::sleep(Duration::from_secs(1));
            result
        }
        "restart" => {
            println!(r#"{{"manual_restart_window_seconds":30}}"#);
            std::thread::sleep(Duration::from_secs(30));
            record("old.GetWindow", unsafe { view.GetWindow() });
            Ok(())
        }
        "observe" => Ok(()),
        _ => unreachable!(),
    };
    let fresh = record("reacquire", shell::desktop_view()).ok_or("A: reacquire")?;
    let after = record("after", snapshot(&fresh)).ok_or("A: after")?;
    let before = before.ok_or("A: before")?;
    println!(
        r#"{{"same_positions":{},"same_selection":{},"same_view_state":{},"same_visibility":{},"same_foreground":{},"same_focus":{}}}"#,
        before.positions == after.positions,
        before.selection == after.selection,
        before.state == after.state,
        before.list_visible == after.list_visible,
        before.foreground == after.foreground,
        before.focus == after.focus
    );
    result
}
