use super::*;
use crate::shell::{load_shortcut, siblings};
use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{HINSTANCE, LPARAM, WPARAM},
    System::SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT},
    UI::Shell::{CFSTR_LOGICALPERFORMEDDROPEFFECT, SHCreateDataObject, SLGP_RAWPATH},
};
use windows_sys::Win32::System::{StationsAndDesktops as desk, Threading::GetCurrentThreadId};

const PAYLOAD: &str = "本次 Shell 拖放的唯一测试数据";
const REFERENCE: POINTL = POINTL {
    x: -29500,
    y: -29890,
};
const FOLDER: POINTL = POINTL {
    x: -29900,
    y: -29900,
};

// The desktop is never made the input desktop. One test harness thread owns
// both the OLE initialization and every window / COM object on this desktop.
struct PrivateDesktop(desk::HDESK, desk::HDESK);

impl PrivateDesktop {
    fn new() -> Result<Self> {
        unsafe {
            let previous = desk::GetThreadDesktop(GetCurrentThreadId());
            let name: Vec<_> = format!("DesktopDrawing.OleTests.{}", std::process::id())
                .encode_utf16()
                .chain([0])
                .collect();
            let desktop = desk::CreateDesktopW(
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                desk::DESKTOP_CREATEWINDOW | desk::DESKTOP_READOBJECTS | desk::DESKTOP_WRITEOBJECTS,
                std::ptr::null(),
            );
            if desktop.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            if desk::SetThreadDesktop(desktop) == 0 {
                let error = std::io::Error::last_os_error();
                desk::CloseDesktop(desktop);
                return Err(error.into());
            }
            Ok(Self(previous, desktop))
        }
    }
}

impl Drop for PrivateDesktop {
    fn drop(&mut self) {
        unsafe {
            desk::SetThreadDesktop(self.0);
            desk::CloseDesktop(self.1);
        }
    }
}

struct Ole;

impl Drop for Ole {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

struct Window(HWND);

impl Window {
    fn new() -> Result<Self> {
        let window = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Desktop Drawing OLE Fixture"),
                WS_POPUP,
                -30000,
                -30000,
                80,
                80,
                None,
                None,
                Some(HINSTANCE::default()),
                None,
            )?
        };
        Ok(Self(window))
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        window_destroying(self.0);
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        let id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root =
            std::env::temp_dir().join(format!("DesktopDrawing.Ole.{}.{id}", std::process::id()));
        fs::create_dir(&root)?;
        Ok(Self(root))
    }

    fn sub(&self, name: &str) -> Result<PathBuf> {
        let path = self.0.join(name);
        fs::create_dir(&path)?;
        Ok(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // This path was minted and created by this test, never supplied by an
        // Explorer selection or command-line argument.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_for(f: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        if f() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        sleep(Duration::from_millis(20));
    }
}

fn text(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn explorer_data(window: HWND, path: &Path) -> Result<IDataObject> {
    // This is the same filesystem Shell folder IDataObject used by Explorer,
    // without the app's outgoing receipt guard or synthetic file paths.
    let (parent, children, _pidls) = siblings(&[path.to_owned()])?;
    Ok(unsafe { parent.GetUIObjectOf(window, &children, None)? })
}

fn raw_drop(
    target: &IDropTarget,
    data: &IDataObject,
    point: POINTL,
    keys: MODIFIERKEYS_FLAGS,
    allowed: DROPEFFECT,
) -> Result<(DROPEFFECT, DROPEFFECT)> {
    let (mut hover, mut result) = (allowed, allowed);
    unsafe {
        target.DragEnter(data, keys | MK_LBUTTON, point, &mut hover)?;
        target.Drop(data, keys, point, &mut result)?;
    }
    Ok((hover, result))
}

fn links_in(dir: &Path) -> Result<Vec<PathBuf>> {
    fs::read_dir(dir)?
        .map(|entry| Ok(entry?.path()))
        .filter(|entry| {
            entry.as_ref().map_or(true, |path: &PathBuf| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            })
        })
        .collect()
}

fn shortcut_target(path: &Path) -> Result<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    let mut buffer = [0u16; 1024];
    unsafe {
        load_shortcut(path)?.GetPath(&mut buffer, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
    }
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .ok_or("缺少目标路径")?;
    Ok(OsString::from_wide(&buffer[..end]).into())
}

#[test]
#[ignore = "uses a private Win32 desktop; never activates or switches it"]
fn native_ole_private_reference_and_cancel() -> Result<()> {
    let _desktop = PrivateDesktop::new()?;
    unsafe {
        OleInitialize(None)?;
    }
    let _ole = Ole;
    let window = Window::new()?;
    let scratch = Scratch::new()?;
    let incoming_dir = scratch.sub("Explorer")?;
    let actual = scratch.sub("Actual directory")?;
    let observed = Rc::new(RefCell::new(Vec::new()));
    let reports = Rc::new(RefCell::new(Vec::new()));
    let target_item = resolve(&actual)?;
    let win_dest = target_item.clone();
    let reg = Registration::new(
        window.0,
        |location| match location.point.x {
            x if x == REFERENCE.x => Some(Destination::Reference),
            _ => None,
        },
        {
            let observed = observed.clone();
            move |location, items| {
                if location.point != screen(REFERENCE) || location.local {
                    return Err("unexpected reference route".into());
                }
                let mut paths = Vec::with_capacity(items.len());
                for item in items {
                    if !item.filesystem || item.path != super::data::ShellItem::new(item.item)?.path
                    {
                        return Err("unexpected Shell identity".into());
                    }
                    paths.push(item.path);
                }
                observed.borrow_mut().extend(paths);
                Ok(true)
            }
        },
        {
            let reports = reports.clone();
            move |feedback| {
                reports
                    .borrow_mut()
                    .push(feedback.map(|feedback| feedback.effect.0))
            }
        },
    )?;
    let file = incoming_dir.join("引用.txt");
    fs::write(&file, PAYLOAD)?;
    let data = explorer_data(window.0, &file)?;
    assert!(matches!(
        data::ItemFormat::query(&data),
        data::ItemFormat::IdList(_)
    ));
    let (hover, effect) = raw_drop(&reg._target, &data, REFERENCE, MK_SHIFT, TRANSFER)?;
    assert_eq!((hover, effect), (DROPEFFECT_LINK, DROPEFFECT_LINK));
    assert_eq!(observed.borrow().as_slice(), std::slice::from_ref(&file));
    assert_eq!(reports.borrow().as_slice(), [Some(DROPEFFECT_LINK.0), None]);
    assert_eq!(data::effect(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT), None);
    assert_eq!(text(&file)?.as_deref(), Some(PAYLOAD));
    assert_eq!(fs::read_dir(&actual)?.count(), 0);
    let virtual_name = Path::new("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");
    let (mixed, mixed_allowance) = source::payload(&[resolve(&file)?, resolve(virtual_name)?])?;
    assert_eq!(mixed_allowance, DROPEFFECT_LINK);
    let mixed_items = data::ItemFormat::query(&mixed).read(&mixed)?;
    assert_eq!(mixed_items.len(), 2);
    assert!(mixed_items[0].filesystem && mixed_items[0].path == file);
    assert!(!mixed_items[1].filesystem && mixed_items[1].path == virtual_name);
    let mut rows = vec![
        json!({"path": file, "phase": "Explorer → managed reference", "hover": hover.0,
        "effect": effect.0, "source_text": text(&file)?, "directory_entries": 0}),
    ];
    rows.push(json!({"phase":"mixed outgoing PIDL identities","allowed":mixed_allowance.0,
        "locators":mixed_items.iter().map(|item| (&item.path,item.filesystem)).collect::<Vec<_>>()}));
    let (_, effect) = raw_drop(&reg._target, &data, REFERENCE, MK_SHIFT, DROPEFFECT_MOVE)?;
    assert_eq!(effect, DROPEFFECT_NONE);
    let mut offered = TRANSFER;
    unsafe {
        reg._target
            .DragEnter(&data, MK_LBUTTON, REFERENCE, &mut offered)?;
        reg._target.DragLeave()?;
    }
    assert_eq!(observed.borrow().len(), 1);
    assert_eq!(text(&file)?.as_deref(), Some(PAYLOAD));
    rows.push(
        json!({"phase":"move-only rejection + reference cancel","effect":effect.0,
        "accepted_references": observed.borrow().len(), "source_text":text(&file)?}),
    );

    let lease = reg.lease();
    reg.revoke();
    assert!(!lease.valid());
    let target = NativeTarget::bind(window.0, &win_dest)?;
    let active = Registration::new(
        window.0,
        move |location| {
            (location.point == screen(FOLDER))
                .then(|| Destination::Native(target.clone()))
        },
        |_, _| Err("directory drop must not modify managed references".into()),
        |_| {},
    )?;
    assert!(active.lease().valid());
    assert!(Registration::new(window.0, |_| None, |_, _| Ok(false), |_| {}).is_err());
    assert!(
        active.lease().valid(),
        "failed replacement must keep the existing registration"
    );
    drop(reg); // The old guard must not revoke the replacement.
    assert!(active.lease().valid());

    let cancel_file = incoming_dir.join("Explorer-cancel.txt");
    fs::write(&cancel_file, PAYLOAD)?;
    let data = explorer_data(window.0, &cancel_file)?;
    let mut offered = TRANSFER;
    unsafe {
        active
            ._target
            .DragEnter(&data, MK_LBUTTON | MK_SHIFT, FOLDER, &mut offered)?;
        active._target.DragLeave()?;
    }
    assert_eq!(offered, DROPEFFECT_MOVE);
    let (_, after_cancel) = raw_drop_after_leave(&active._target, &data)?;
    assert_eq!(after_cancel, DROPEFFECT_NONE);
    assert_eq!(text(&cancel_file)?.as_deref(), Some(PAYLOAD));
    assert!(!actual.join(cancel_file.file_name().unwrap()).exists());
    rows.push(
        json!({"phase":"directory cancel","effect_after_leave":after_cancel.0,
        "source":cancel_file,"source_text":text(&cancel_file)?,"destination_present":false}),
    );

    let unsupported: IDataObject = unsafe { SHCreateDataObject(None, None, None)? };
    let (hover, effect) = raw_drop(&active._target, &unsupported, FOLDER, MK_CONTROL, TRANSFER)?;
    assert_eq!((hover, effect), (DROPEFFECT_NONE, DROPEFFECT_NONE));
    assert_eq!(fs::read_dir(&actual)?.count(), 0);
    rows.push(
        json!({"phase":"native directory rejects unsupported Shell format",
        "hover":hover.0,"effect":effect.0,"entries":0}),
    );

    let failure = incoming_dir.join("非目录.txt");
    fs::write(&failure, PAYLOAD)?;
    let failed = FolderDrag::from_items(window.0, &[resolve(&cancel_file)?], &resolve(&failure)?)
        .err()
        .ok_or("non-directory accepted")?
        .to_string();
    assert_eq!(text(&failure)?.as_deref(), Some(PAYLOAD));
    assert_eq!(text(&cancel_file)?.as_deref(), Some(PAYLOAD));
    rows.push(
        json!({"phase":"reject a non-directory exact Shell item","error":failed,
        "source_text":text(&cancel_file)?,"target_text":text(&failure)?}),
    );

    // WM_DESTROY's early revocation renders the old source incapable of
    // running its native drag loop, including from a nested teardown path.
    let lease = active.lease();
    let shown = DisplayedSource::new(
        resolve(&cancel_file)?,
        cancel_file.clone(),
        Some(PressWitness::Entry(EntryWitness::read(&cancel_file)?)),
    )?;
    unsafe {
        // This enters DoDragDrop on the private desktop, with no physical
        // cursor/window interaction and an Escape queued to the test STA.
        PostThreadMessageW(GetCurrentThreadId(), WM_KEYDOWN, WPARAM(0x1b), LPARAM(1))?;
    }
    assert_eq!(
        start_drag(&lease, std::slice::from_ref(&shown), || true)?,
        DROPEFFECT_NONE
    );
    window_destroying(window.0);
    assert!(!lease.valid());
    assert_eq!(
        start_drag(&lease, std::slice::from_ref(&shown), || true)?,
        DROPEFFECT_NONE
    );
    assert_eq!(text(&cancel_file)?.as_deref(), Some(PAYLOAD));
    rows.push(
        json!({"phase":"private DoDragDrop without eligible destination; source revoked",
        "effect":0,"active_after_revoke":lease.valid(),"source_text":text(&cancel_file)?}),
    );
    evidence("native-ole-private.json", &rows)
}

#[test]
#[ignore = "real Shell copy/move/link between fresh temporary directories; hidden nonactivating HWND"]
fn native_ole_directory_transfers() -> Result<()> {
    // Shell's directory transfer worker requires a normal Win32 desktop.
    // No activation, Explorer view, mouse injection or DoDragDrop here.
    unsafe {
        OleInitialize(None)?;
    }
    let _ole = Ole;
    let window = Window::new()?;
    let scratch = Scratch::new()?;
    let incoming = scratch.sub("Explorer")?;
    let actual = scratch.sub("Actual directory")?;
    let outside = scratch.sub("Outgoing destination")?;
    let item = resolve(&actual)?;
    let target = NativeTarget::bind(window.0, &item)?;
    let reg = Registration::new(
        window.0,
        move |location| {
            (location.point == screen(FOLDER))
                .then(|| Destination::Native(target.clone()))
        },
        |_, _| Err("directory drop must not modify managed references".into()),
        |_| {},
    )?;
    let mut rows = Vec::new();
    for (phase, keys, want) in [
        ("copy", MK_CONTROL, DROPEFFECT_COPY),
        ("move", MK_SHIFT, DROPEFFECT_MOVE),
        ("link", MK_CONTROL | MK_SHIFT, DROPEFFECT_LINK),
    ] {
        let file = actual.join(format!("App-{phase}.txt"));
        fs::write(&file, PAYLOAD)?;
        let (data, offered) = source::payload(&[resolve(&file)?])?;
        assert_eq!(offered, TRANSFER);
        let mut folder = NativeTarget::bind(window.0, &resolve(&outside)?)?.hover();
        let hover = folder.update(&data, FOLDER, MK_LBUTTON | keys, offered)?;
        assert_eq!(hover, want);
        eprintln!("outgoing native Shell {phase}");
        let immediate = folder.finish(&data, FOLDER, keys, offered)?;
        rows.push(verify_fs(&file, &outside, phase, hover, immediate, &data)?);

        let file = incoming.join(format!("Explorer-{phase}.txt"));
        fs::write(&file, PAYLOAD)?;
        let data = explorer_data(window.0, &file)?;
        eprintln!("incoming native Shell {phase}");
        let (hover, immediate) = raw_drop(&reg._target, &data, FOLDER, keys, TRANSFER)?;
        assert_eq!(hover, want);
        rows.push(verify_fs(&file, &actual, phase, hover, immediate, &data)?);
    }
    evidence("native-ole-transfers.json", &rows)
}

fn evidence(name: &str, rows: &[Value]) -> Result<()> {
    let report = crate::fixture::report_path(
        &Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
            .join("test/output/self-draw-desktop")
            .join(name),
    )?;
    fs::write(&report, serde_json::to_vec_pretty(rows)?)?;
    println!("native OLE evidence: {}", report.display());
    Ok(())
}

fn raw_drop_after_leave(
    target: &IDropTarget,
    data: &IDataObject,
) -> Result<(DROPEFFECT, DROPEFFECT)> {
    let mut effect = TRANSFER;
    unsafe {
        target.Drop(data, MK_SHIFT, FOLDER, &mut effect)?;
    }
    Ok((DROPEFFECT_NONE, effect))
}

fn verify_fs(
    source: &Path,
    folder: &Path,
    phase: &str,
    hover: DROPEFFECT,
    immediate: DROPEFFECT,
    data: &IDataObject,
) -> Result<Value> {
    let name = source.file_name().unwrap();
    let dest = folder.join(name);
    let link = if phase == "link" {
        assert!(wait_for(
            || links_in(folder).is_ok_and(|links| !links.is_empty())
        ));
        let links = links_in(folder)?;
        let link = links
            .iter()
            .find(|path| shortcut_target(path).is_ok_and(|target| target == source))
            .ok_or("Shell did not create a .lnk pointing to the exact source")?;
        assert!(!dest.exists());
        Some(json!({"path":link, "stored_target":shortcut_target(link)?}))
    } else {
        assert!(wait_for(
            || text(&dest).is_ok_and(|value| value.as_deref() == Some(PAYLOAD))
        ));
        None
    };
    if phase == "move" {
        assert!(wait_for(|| !source.exists()));
    } else {
        assert_eq!(text(source)?.as_deref(), Some(PAYLOAD));
    }
    Ok(
        json!({"phase":phase, "source":source, "source_text":text(source)?, "destination":dest,
        "destination_text":text(&dest)?, "hover":hover.0,"immediate":immediate.0,"shortcut":link,
        "shell_logical": data::effect(data, CFSTR_LOGICALPERFORMEDDROPEFFECT).map(|effect|effect.0)}),
    )
}
