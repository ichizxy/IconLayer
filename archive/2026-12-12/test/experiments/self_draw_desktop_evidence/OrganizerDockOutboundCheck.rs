//! OUT1: actual Window mouse threshold, actual outgoing Shell IDataObject, actual
//! disposable directory COM target. The private driver replaces only the physical
//! OLE loop for accepted drops; a separate Escape case enters native DoDragDrop.
use super::*;
use crate::shell::drag_drop::{self, Destination, Registration, with_drag_driver_for_test};
use organizer::{Bounds, BoxId, Command, ContainerForm, Home, ItemPlacement, Position};
use std::{
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, POINT, POINTL, S_OK},
        System::{
            Com::{CoTaskMemFree, IDataObject, STGM_READ},
            SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS},
        },
    },
    core::HRESULT,
};

#[test]
#[ignore = "uses only an inactive Win32 desktop and owned disposable Shell directories"]
fn organizer_outbound_pin_mouse_to_shell_directory() {
    std::thread::spawn(|| check().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

struct Ole;
impl Drop for Ole {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

struct Keyboard([u8; 256]);
impl Keyboard {
    fn held(mods: MODIFIERKEYS_FLAGS) -> Result<Self> {
        let mut original = [0; 256];
        if unsafe { keys::GetKeyboardState(original.as_mut_ptr()) } == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        let mut scoped = original;
        scoped[keys::VK_LBUTTON as usize] |= 128;
        scoped[0x11] = if mods.contains(MK_CONTROL) { 128 } else { 0 };
        scoped[0x10] = if mods.contains(MK_SHIFT) { 128 } else { 0 };
        if unsafe { keys::SetKeyboardState(scoped.as_ptr()) } == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        let restore = Self(original);
        assert!(unsafe { keys::GetKeyState(i32::from(keys::VK_LBUTTON)) } < 0);
        Ok(restore)
    }
}
impl Drop for Keyboard {
    fn drop(&mut self) {
        unsafe {
            let _ = keys::SetKeyboardState(self.0.as_ptr());
        }
    }
}

struct Receiver {
    hwnd: HWND,
    registration: Option<Registration>,
    seen_as_local: Rc<RefCell<Vec<bool>>>,
    point: POINTL,
}
impl Receiver {
    fn new(resolved_path: &Path) -> Result<Self> {
        // Visible only on the non-input fixture desktop, outside the owned
        // source HWND's 800×520 scene; no Explorer window is opened.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("OUT1 owned receiver"),
                WS_POPUP | WS_VISIBLE,
                840,
                96,
                152,
                160,
                None,
                None,
                None,
                None,
            )?
        };
        let point = POINTL { x: 890, y: 144 };
        let seen_as_local = Rc::new(RefCell::new(Vec::new()));
        let mut receiver = Self {
            hwnd,
            registration: None,
            seen_as_local,
            point,
        };
        let target = drag_drop::NativeTarget::bind(hwnd, &drag_drop::resolve(resolved_path)?).ok();
        let flags = receiver.seen_as_local.clone();
        receiver.registration = Some(Registration::new(
            hwnd,
            move |location| {
                let at = location.point;
                if at.x != point.x || at.y != point.y {
                    return None;
                }
                flags.borrow_mut().push(location.local);
                target.clone().map(Destination::Native)
            },
            |_, _| Err("A real external directory must not edit managed references".into()),
            |_| {},
        )?);
        let actual = unsafe {
            WindowFromPoint(POINT {
                x: point.x,
                y: point.y,
            })
        };
        // Non-input desktops can have no system pointer receiver. Use the
        // regular folder route to enter the source; never replace
        // WindowFromPoint or act on a third-party window.
        assert!(actual.is_invalid() || actual == hwnd);
        Ok(receiver)
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        drop(self.registration.take());
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Copy,
    Move,
    Link,
    Cancel,
    Reject,
    NativeEscape,
}
impl Case {
    fn is_shortcut(self) -> bool {
        matches!(self, Self::Copy | Self::NativeEscape)
    }
    fn name(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Move => "move",
            Self::Link => "link",
            Self::Cancel => "cancel",
            Self::Reject => "non-directory-reject",
            Self::NativeEscape => "native-loop-escape",
        }
    }
    fn form(self) -> &'static str {
        match self {
            Self::Move | Self::Cancel | Self::Reject => "box",
            _ => "dock",
        }
    }
    fn keys(self) -> MODIFIERKEYS_FLAGS {
        match self {
            Self::Move => MK_SHIFT,
            Self::Link => MK_CONTROL | MK_SHIFT,
            _ => MK_CONTROL,
        }
    }
    fn desired_hover(self) -> DROPEFFECT {
        match self {
            Self::Move => DROPEFFECT_MOVE,
            Self::Link => DROPEFFECT_LINK,
            Self::Reject => DROPEFFECT_NONE,
            _ => DROPEFFECT_COPY,
        }
    }
    fn expected_effect(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Move => "move",
            Self::Link => "link",
            _ => "none",
        }
    }
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    Ok(fs::write(path, serde_json::to_vec_pretty(value)?)?)
}

fn safe_directory(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err("Fixture root must be an absolute directory".into());
    }
    for p in path.ancestors() {
        let meta = fs::symlink_metadata(p)?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err("A fixture directory or ancestor is a reparse point".into());
        }
    }
    Ok(())
}

fn canary(root: &Path, stamp: u128) -> Result<(PathBuf, PathBuf, String)> {
    let token = format!("{stamp:032x}");
    let dir = root.join(format!("m1-shell-canary-{token}"));
    fs::create_dir(&dir)?;
    let exe = dir.join("OpenProof.exe");
    let source = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/fixtures/self-draw-desktop/organizer-open-canary.rs");
    let build =
        std::process::Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition=2024", "--crate-name", "out1_open_canary"])
            .arg(source)
            .arg("-o")
            .arg(&exe)
            .output()?;
    if !build.status.success() {
        return Err(String::from_utf8_lossy(&build.stderr).into_owned().into());
    }
    Ok((exe, dir.join("open.jsonl"), token))
}

fn exact_source(object: &IDataObject) -> Result<PathBuf> {
    let items: IShellItemArray = unsafe { SHCreateShellItemArrayFromDataObject(object)? };
    if unsafe { items.GetCount()? } != 1 {
        return Err("The actual outgoing object did not bind just one source".into());
    }
    let item = unsafe { items.GetItemAt(0)? };
    let location = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
    let value = unsafe { location.to_string() };
    unsafe {
        CoTaskMemFree(Some(location.0.cast()));
    }
    Ok(PathBuf::from(value?))
}

fn saved_link(path: &Path) -> Result<(PathBuf, String)> {
    use windows::Win32::System::Com::CLSCTX_INPROC_SERVER;
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let mut target = [0; 4096];
    let mut args = [0; 4096];
    unsafe {
        link.cast::<IPersistFile>()?
            .Load(PCWSTR(name.as_ptr()), STGM_READ)?;
        link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        link.GetArguments(&mut args)?;
    }
    let text = |v: &[u16]| -> Result<String> {
        Ok(String::from_utf16(
            &v[..v.iter().position(|&ch| ch == 0).unwrap_or(v.len())],
        )?)
    };
    Ok((PathBuf::from(text(&target)?), text(&args)?))
}

fn wait_disk(condition: impl Fn() -> bool) -> Result<()> {
    let start = Instant::now();
    while !condition() {
        if start.elapsed() >= Duration::from_secs(4) {
            return Err("Native file operation did not settle".into());
        }
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn center(bounds: &Value) -> Point {
    let n = |i: usize| bounds[i].as_i64().unwrap() as i32;
    Point {
        x: (n(0) + n(2)) / 2,
        y: (n(1) + n(3)) / 2,
    }
}

fn mouse(probe: &Probe, msg: u32, at: Point, keys: MODIFIERKEYS_FLAGS) {
    let xy = (at.x as u16 as u32 | (at.y as u16 as u32) << 16) as isize;
    unsafe {
        SendMessageW(
            probe.hwnd,
            msg,
            Some(WPARAM(keys.0 as usize)),
            Some(LPARAM(xy)),
        );
    }
}

struct ExpectedDrop<'a> {
    case: Case,
    target: &'a IDropTarget,
    at: POINTL,
    expected_path: &'a Path,
}

fn payload_driver(
    expected: ExpectedDrop<'_>,
    actual: &IDataObject,
    source: &IDropSource,
    allowed: DROPEFFECT,
    evidence: &RefCell<Option<Value>>,
) -> Result<(HRESULT, DROPEFFECT)> {
    let ExpectedDrop {
        case,
        target,
        at,
        expected_path,
    } = expected;
    let path = exact_source(actual)?;
    // Check the exact acknowledged source before allowing even a temp I/O.
    if path != expected_path {
        return Err("The Windows data object did not identify the scoped source".into());
    }
    if !allowed.contains(DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK) {
        return Err(
            "The scoped filesystem source did not offer the three native operations".into(),
        );
    }
    let keys = case.keys();
    let held = keys | MK_LBUTTON;
    if unsafe { source.QueryContinueDrag(false, held) } != S_OK {
        return Err("The actual local press did not keep the production source valid".into());
    }
    let mut hover = allowed;
    unsafe {
        target.DragEnter(actual, held, at, &mut hover)?;
    }
    if hover != case.desired_hover() {
        return Err(format!(
            "Shell target negotiated {}, expected {}",
            hover.0,
            case.desired_hover().0
        )
        .into());
    }
    let mut effect = allowed;
    let release = unsafe {
        if case == Case::Cancel {
            let escape = source.QueryContinueDrag(true, held);
            if escape != DRAGDROP_S_CANCEL {
                return Err("Production source did not recognize cancel".into());
            }
            target.DragLeave()?;
            effect = DROPEFFECT_NONE;
            escape
        } else {
            let release = source.QueryContinueDrag(false, keys);
            if release != DRAGDROP_S_DROP {
                return Err("Production source did not authorize release".into());
            }
            target.Drop(actual, keys, at, &mut effect)?;
            release
        }
    };
    evidence.replace(Some(json!({
        "source_object_path":path,"offered":allowed.0,"native_hover":hover.0,"immediate_from_target":effect.0,
        "source_query_continue_hr":format!("{:#010x}",release.0 as u32),
        "release_driver":"private queued gesture + direct registered target; not physical OLE routing",
    })));
    Ok((release, effect))
}

fn dock_tile<'a>(state: &'a Value, dock: BoxId, item: &Value) -> &'a Value {
    state["organizer_ui"]["docks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == dock.0)
        .unwrap()["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"]["item"] == *item)
        .unwrap()
}

fn dock_order(state: &Value, dock: BoxId) -> Vec<Value> {
    state["organizer"]["boxes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == dock.0)
        .unwrap()["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["item"].clone())
        .collect()
}

fn without_external_drag(action: impl FnOnce() -> Result<()>) -> Result<()> {
    let calls = Rc::new(Cell::new(0));
    let witness = calls.clone();
    let r = with_drag_driver_for_test(
        move |_, _, _| {
            witness.set(witness.get() + 1);
            Ok((DRAGDROP_S_CANCEL, DROPEFFECT_NONE))
        },
        action,
    );
    r?;
    assert_eq!(
        calls.get(),
        0,
        "within-bar operation wrongly reached the external source"
    );
    Ok(())
}

fn in_bar_controls(
    probe: &Probe,
    dock: BoxId,
    a: &Path,
    b: &Path,
    canary: &(PathBuf, PathBuf, String),
) -> Result<Value> {
    let stables = {
        let mut model = probe.state.model.borrow_mut();
        let a = model
            .entries
            .iter()
            .find(|entry| entry.path == a)
            .unwrap()
            .identity
            .clone();
        let b = model
            .entries
            .iter()
            .find(|entry| entry.path == b)
            .unwrap()
            .identity
            .clone();
        model.commit_organizer(Command::PinItems {
            id: dock,
            items: vec![b.clone()],
            sources: vec![],
            before: None,
        })?;
        model.paint(probe.hwnd, &*probe.host)?;
        [serde_json::to_value(a)?, serde_json::to_value(b)?]
    };
    let initial = probe.state.model.borrow().inspect();
    assert_eq!(dock_order(&initial, dock), stables);
    let origin = center(&dock_tile(&initial, dock, &stables[1])["icon"]);
    let first = &dock_tile(&initial, dock, &stables[0])["hit"];
    let destination = Point {
        x: first[0].as_i64().unwrap() as i32 + 4,
        y: center(first).y,
    };
    let no_mods = MODIFIERKEYS_FLAGS(0);
    without_external_drag(|| {
        let _keys = Keyboard::held(no_mods)?;
        mouse(probe, WM_LBUTTONDOWN, origin, MK_LBUTTON);
        mouse(probe, WM_MOUSEMOVE, destination, MK_LBUTTON);
        mouse(probe, WM_LBUTTONUP, destination, no_mods);
        Ok(())
    })?;
    let reordered = probe.state.model.borrow().inspect();
    assert_eq!(
        dock_order(&reordered, dock),
        [stables[1].clone(), stables[0].clone()]
    );
    assert_eq!(reordered["open_dispatches"], 0);
    assert!(!canary.1.exists(), "within-bar reorder launched its source");

    // This deliberate control opens only the newly compiled no-window canary.
    // All outbound cases above have marker=0; never open any regular fixture
    // file with the user's handler to prove the shortcut path.
    assert_eq!(
        saved_link(a)?,
        (canary.0.clone(), format!("\"{}\"", canary.2))
    );
    let a_moved = center(&dock_tile(&reordered, dock, &stables[0])["icon"]);
    without_external_drag(|| {
        let _keys = Keyboard::held(no_mods)?;
        mouse(probe, WM_LBUTTONDOWN, a_moved, MK_LBUTTON);
        mouse(probe, WM_LBUTTONUP, a_moved, no_mods);
        Ok(())
    })?;
    wait_disk(|| canary.1.is_file())?;
    let launched = fs::read_to_string(&canary.1)?;
    let markers = launched
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<serde_json::Result<Vec<_>>>()?;
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0]["token"], canary.2);
    let clicked = probe.state.model.borrow().inspect();
    assert_eq!(clicked["open_dispatches"], 1);
    assert_eq!(clicked["last_action"]["paths"], json!([a]));
    assert_eq!(reordered["organizer"], clicked["organizer"]);
    Ok(
        json!({"mouse_reorder_stayed_in_bar":true,"ordered_ids":dock_order(&reordered,dock),
        "ordinary_click_opened_only_owned_canary":true,"marker":markers[0],"click_source":a,"external_drag_starts":0}),
    )
}

fn run_case(
    out: &Path,
    root: &Path,
    case: Case,
    canary: &(PathBuf, PathBuf, String),
) -> Result<Value> {
    let scope = root.join(case.name());
    fs::create_dir(&scope)?;
    let source_dir = scope.join("Source");
    let destination = scope.join("Destination");
    fs::create_dir(&source_dir)?;
    fs::create_dir(&destination)?;
    let filename = if case == Case::Link {
        "A-source-folder"
    } else if case.is_shortcut() {
        "A-source.lnk"
    } else {
        "A-source.txt"
    };
    let a = source_dir.join(filename);
    let b = source_dir.join("B-control.txt");
    let folder_child = a.join("owned-child.txt");
    let payload_bytes = if case == Case::Link {
        fs::create_dir(&a)?;
        fs::write(
            &folder_child,
            b"OUT1 original child stays in the source folder",
        )?;
        &folder_child
    } else if case.is_shortcut() {
        shortcut(&a, &canary.0, Some(Path::new(&canary.2)))?;
        &a
    } else {
        fs::write(&a, format!("OUT1 exclusive {} payload", case.name()))?;
        &a
    };
    fs::write(&b, b"OUT1 unselected")?;
    let bytes = fs::read(payload_bytes)?;
    let control_bytes = fs::read(&b)?;
    let reject = destination.join("Not-a-folder.txt");
    if case == Case::Reject {
        fs::write(&reject, b"Only a non-directory rejection fixture")?;
    }
    let store = scope.join("layout.json");
    let probe = Probe::new_in(
        &[a.as_path(), b.as_path(), destination.as_path()],
        true,
        Some(store),
    )?;
    probe.state.bind_transfer(probe.hwnd)?;
    let receiver = Receiver::new(if case == Case::Reject {
        &reject
    } else {
        &destination
    })?;

    let owner = BoxId(1);
    let pin = BoxId(2);
    let source_id = {
        let mut m = probe.state.model.borrow_mut();
        let source_id = m
            .entries
            .iter()
            .find(|e| e.path == a)
            .unwrap()
            .identity
            .clone();
        let folder_id = m
            .entries
            .iter()
            .find(|e| e.path == destination && e.folder)
            .unwrap()
            .identity
            .clone();
        m.commit_organizer(Command::PlaceItems {
            items: vec![ItemPlacement {
                item: folder_id,
                position: Some(Position { x: 665, y: 125 }),
            }],
            home: Home::Desktop,
            before: None,
        })?;
        for (title, x) in [("Source owner", 28), ("Transfer pin", 334)] {
            m.commit_organizer(Command::AddBox {
                title: title.into(),
                bounds: Bounds {
                    x,
                    y: 48,
                    width: 266,
                    height: 238,
                },
            })?;
        }
        m.commit_organizer(Command::Place {
            item: source_id.clone(),
            home: Home::Box(owner),
        })?;
        m.commit_organizer(Command::SetContainerForm {
            id: pin,
            form: ContainerForm::Dock,
            first_box_bounds: None,
        })?;
        m.commit_organizer(Command::PinItems {
            id: pin,
            items: vec![source_id.clone()],
            sources: vec![],
            before: None,
        })?;
        if case.form() == "box" {
            m.commit_organizer(Command::SetContainerForm {
                id: pin,
                form: ContainerForm::Box,
                first_box_bounds: None,
            })?;
        }
        m.paint(probe.hwnd, &*probe.host)?;
        source_id
    };
    let before = probe.state.model.borrow().inspect();
    let stable = serde_json::to_value(&source_id)?;
    let container = before["organizer"]["boxes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == pin.0)
        .unwrap();
    assert_eq!(container["form"], case.form());
    assert!(
        container["members"].as_array().unwrap().is_empty(),
        "the emitter must be only a pin in this container"
    );
    let own = before["organizer"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == stable)
        .unwrap();
    assert_eq!(own["home"], json!({"kind":"box","box_id":owner.0}));
    assert_eq!(
        before["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["organizer_id"] == stable)
            .unwrap()["folder"],
        case == Case::Link,
        "The LINK case must originate at a real folder pin, never a file/icon stand-in",
    );
    let ui = &before["organizer_ui"][if case.form() == "box" {
        "boxes"
    } else {
        "docks"
    }];
    let panel = ui
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == pin.0)
        .unwrap();
    let items = &panel[if case.form() == "box" {
        "decorations"
    } else {
        "tiles"
    }];
    let tile = items
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"]["item"] == stable)
        .unwrap();
    let at = center(&tile["icon"]);
    let rows = before["items"].as_array().unwrap();
    let folder_value = serde_json::to_value(&destination)?;
    let visible_folder = rows
        .iter()
        .find(|row| row["source"] == folder_value && row["folder"] == true)
        .unwrap();
    let away = center(&visible_folder["icon"]);
    assert_eq!(
        probe
            .state
            .model
            .borrow()
            .shell_item_hit(away)
            .map(|entry| &entry.path),
        Some(&destination),
        "the drag must hit the visible folder"
    );
    let mods = case.keys();
    let held = mods | MK_LBUTTON;
    {
        // Ctrl/Shift on the initial press selects a group. Select the single
        // reference first, then request a transfer effect during the drag.
        let _initial = Keyboard::held(MODIFIERKEYS_FLAGS(0))?;
        mouse(&probe, WM_LBUTTONDOWN, at, MK_LBUTTON);
    }
    let _keyboard = Keyboard::held(mods)?;
    assert_ne!(
        probe.state.model.borrow().inspect()["captured"],
        false,
        "actual production receiver did not own the pin press"
    );
    let below = Point {
        x: at.x + 1,
        y: at.y,
    };
    mouse(&probe, WM_MOUSEMOVE, below, held);
    let small = probe.state.model.borrow().inspect();
    assert_eq!(
        small["last_action"], before["last_action"],
        "the below-threshold point must not start any drag"
    );
    assert_eq!(small["open_dispatches"], before["open_dispatches"]);
    let capture = Rc::new(RefCell::new(None));
    if case == Case::NativeEscape {
        // Only this private source thread's own queue, as in the existing
        // native_ole_private test; not a device or user-desktop keystroke.
        let thread = unsafe { GetCurrentThreadId() };
        unsafe {
            PostThreadMessageW(
                thread,
                WM_KEYDOWN,
                WPARAM(usize::from(keys::VK_ESCAPE)),
                LPARAM(1),
            )?;
        }
        mouse(&probe, WM_MOUSEMOVE, away, held);
        let mut msg = MSG::default();
        assert!(
            !unsafe {
                PeekMessageW(
                    &mut msg,
                    Some(HWND(-1isize as _)),
                    WM_KEYDOWN,
                    WM_KEYDOWN,
                    PM_NOREMOVE,
                )
            }
            .as_bool(),
            "the native loop did not consume the private Escape"
        );
    } else {
        let target = receiver
            .registration
            .as_ref()
            .unwrap()
            .registered_target_for_test();
        let point = receiver.point;
        let original = a.clone();
        let collected = capture.clone();
        with_drag_driver_for_test(
            move |data, source, allowed| {
                payload_driver(
                    ExpectedDrop {
                        case,
                        target: &target,
                        at: point,
                        expected_path: &original,
                    },
                    data,
                    source,
                    allowed,
                    &collected,
                )
            },
            || mouse(&probe, WM_MOUSEMOVE, away, held),
        );
        assert!(
            capture.borrow().is_some(),
            "the actual movement did not reach a successful production Shell source boundary: {:?}",
            probe.state.model.borrow().inspect()["last_action"]
        );
        assert!(!receiver.seen_as_local.borrow().is_empty());
        assert!(
            receiver.seen_as_local.borrow().iter().all(|&local| !local),
            "a distinct external registration must not use the local-source policy"
        );
    }

    let after = probe.state.model.borrow().inspect();
    let evidence = out.join(format!("{}.json", case.name()));
    let mut row = json!({
        "phase": case.name(),"source_form":case.form(),"actual_mouse_down_and_over_threshold":true,
        "source_is_directory": case==Case::Link,
        "press_and_release_open_dispatches":[before["open_dispatches"],after["open_dispatches"]],
        "source":a,"source_button_client":[at.x,at.y],
        "actual_gesture_gate":"explicit modifiers over a real directory icon on the private official canvas",
        "gesture_target_client":[away.x,away.y],"gesture_target_folder":destination,
        "source_feedback":after["last_action"],"handoff":capture.borrow().clone(),
        "used_native_do_drag_drop":case==Case::NativeEscape,
        "owner_and_pin_layout_unchanged":before["organizer"]==after["organizer"],
    });
    write_json(&evidence, &row)?;
    assert_eq!(after["last_action"]["kind"], "external-drag");
    assert_eq!(after["last_action"]["effect"], case.expected_effect());
    assert_eq!(after["open_dispatches"], 0);
    assert_eq!(after["captured"], false);
    assert_eq!(fs::read(&b)?, control_bytes);
    assert!(
        !canary.1.exists(),
        "the private gesture must not launch its exact canary"
    );
    if case != Case::Move {
        assert_eq!(
            before["organizer"], after["organizer"],
            "copy/link/cancel/reject must not change model ownership or layout"
        );
        assert_eq!(fs::read(payload_bytes)?, bytes);
    }
    let copied = destination.join(filename);
    match case {
        Case::Copy | Case::Move => {
            wait_disk(|| copied.is_file() && (case != Case::Move || !a.exists()))?;
            assert_eq!(fs::read(&copied)?, bytes);
            if case == Case::Copy {
                assert_eq!(saved_link(&a)?, saved_link(&copied)?);
                assert_eq!(saved_link(&copied)?.0, canary.0);
            }
            row["destination"] = json!(copied);
            row["exact_bytes"] = json!(true);
        }
        Case::Link => {
            wait_disk(|| fs::read_dir(&destination).is_ok_and(|mut d| d.next().is_some()))?;
            let files = fs::read_dir(&destination)?
                .map(|row| row.map(|r| r.path()))
                .collect::<std::io::Result<Vec<_>>>()?;
            assert_eq!(files.len(), 1);
            assert_eq!(
                files[0].extension().and_then(|ext| ext.to_str()),
                Some("lnk")
            );
            assert_eq!(saved_link(&files[0])?.0, a);
            row["destination"] = json!(files[0]);
            row["shortcut_resolves_to_exact_original"] = json!(true);
            assert!(a.is_dir());
            assert_eq!(fs::read(&folder_child)?, bytes);
            assert_eq!(fs::read_dir(&a)?.count(), 1);
            row["folder_child"] = json!({"path":folder_child,"bytes_unchanged":true});
            assert!(!copied.exists());
        }
        Case::Reject => {
            assert_eq!(
                fs::read(&reject)?,
                b"Only a non-directory rejection fixture"
            );
            assert_eq!(fs::read_dir(&destination)?.count(), 1);
        }
        _ => assert_eq!(fs::read_dir(&destination)?.count(), 0),
    }
    row["source_exists_after_native_operation"] = json!(a.try_exists()?);
    row["control_bytes_unchanged"] = json!(true);
    row["canary_was_not_launched"] = json!(true);
    drop(_keyboard);
    if case == Case::NativeEscape {
        // Publish first so the actual Escape witness is retained even if the
        // separate, deliberate click/reorder control fails afterward.
        write_json(&evidence, &row)?;
        let controls = in_bar_controls(&probe, pin, &a, &b, canary)?;
        write_json(&out.join("in-bar-controls.json"), &controls)?;
        row["separate_in_bar_controls_after_escape"] = controls;
    }
    write_json(&evidence, &row)?;
    Ok(row)
}

fn check() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
    unsafe { OleInitialize(None)? };
    let _ole = Ole;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!(
        "DesktopDrawing.Out1.{}.{stamp}",
        std::process::id()
    ));
    safe_directory(root.parent().unwrap())?;
    fs::create_dir(&root)?;
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("dock-outbound-{}-{stamp}", std::process::id()));
    fs::create_dir_all(out.parent().unwrap())?;
    safe_directory(out.parent().unwrap())?;
    fs::create_dir(&out)?;
    println!("OUT1 scoped evidence: {}", out.display());
    let canary = canary(&root, stamp)?;
    let mut rows = Vec::new();
    for case in [
        Case::Copy,
        Case::Move,
        Case::Link,
        Case::Cancel,
        Case::Reject,
        Case::NativeEscape,
    ] {
        rows.push(run_case(&out, &root, case, &canary)?);
    }
    write_json(
        &out.join("result.json"),
        &json!({"private_desktop":true,"actual_shell_disk_operations":true,
        "system_input_injected":false,"physical_explorer_handoff_proved":false,"rows":rows}),
    )
}
