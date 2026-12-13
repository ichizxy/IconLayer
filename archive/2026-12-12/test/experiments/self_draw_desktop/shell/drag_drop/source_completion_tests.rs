use super::*;
use std::fs;
use crate::shell::drag_drop::{MoveIncomplete, NativeTarget, resolve};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, POINTL},
        System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

struct Apartment(HWND);

impl Apartment {
    fn new() -> Result<Self> {
        unsafe {
            OleInitialize(None)?;
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Native source completion"),
                WS_POPUP,
                -30000,
                -30000,
                80,
                80,
                None,
                None,
                Some(HINSTANCE::default()),
                None,
            );
            match window {
                Ok(window) => Ok(Self(window)),
                Err(error) => {
                    OleUninitialize();
                    Err(error.into())
                }
            }
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
            OleUninitialize();
        }
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        let id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = std::env::temp_dir().join(format!(
            "DesktopDrawing.OleCompletion.{}.{id}",
            std::process::id()
        ));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn store_effect(object: &IDataObject, name: PCWSTR, value: DROPEFFECT) -> Result<()> {
    let format = FORMATETC {
        cfFormat: data::clipboard_format(name).unwrap(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of::<u32>())?;
        let mut medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        };
        let buffer = GlobalLock(memory).cast::<u32>();
        if buffer.is_null() {
            ReleaseStgMedium(&mut medium);
            return Err("无法分配回执".into());
        }
        buffer.write_unaligned(value.0);
        let _ = GlobalUnlock(memory);
        if let Err(error) = object.SetData(&format, &medium, true) {
            ReleaseStgMedium(&mut medium);
            return Err(error.into());
        }
    }
    Ok(())
}

fn native_transfer(
    window: HWND,
    destination: &Path,
    object: &IDataObject,
    allowed: DROPEFFECT,
    keys: MODIFIERKEYS_FLAGS,
    effect: DROPEFFECT,
) -> Result<DROPEFFECT> {
    let mut folder = NativeTarget::bind(window, &resolve(destination)?)?.hover();
    let point = POINTL {
        x: -29900,
        y: -29900,
    };
    assert_eq!(
        folder.update(object, point, keys | MK_LBUTTON, allowed)?,
        effect
    );
    folder.finish(object, point, keys, allowed)
}

fn contents(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn record(
    phase: &str,
    object: &IDataObject,
    immediate: DROPEFFECT,
    result: Result<DROPEFFECT>,
    paths: &[(PathBuf, PathBuf)],
) -> Result<Value> {
    let outcome = match result {
        Ok(effect) => json!({"effect":effect.0}),
        Err(error) => {
            let issue = error
                .downcast_ref::<MoveIncomplete>()
                .ok_or(error.to_string())?;
            json!({"all_originals_present":issue.all_originals_present,"message":issue.to_string()})
        }
    };
    let locations = paths.iter().map(|(source, target)| -> Result<_> {
        Ok(json!({"source":source,"source_text":contents(source)?,"target":target,"target_text":contents(target)?}))
    }).collect::<Result<Vec<_>>>()?;
    Ok(json!({
        "phase":phase, "locations":locations, "immediate":immediate.0,
        "performed":data::raw_effect(object, CFSTR_PERFORMEDDROPEFFECT).map(|effect|effect.0),
        "logical":data::raw_effect(object, CFSTR_LOGICALPERFORMEDDROPEFFECT).map(|effect|effect.0),
        "result":outcome
    }))
}

fn expect_incomplete(result: &Result<DROPEFFECT>, all_present: bool) {
    let error = result.as_ref().expect_err("must not report completed move");
    assert_eq!(
        error
            .downcast_ref::<MoveIncomplete>()
            .unwrap()
            .all_originals_present,
        all_present
    );
}

#[test]
#[ignore = "real Shell transfers between fresh temporary folders with a hidden nonactivating HWND"]
fn native_ole_outbound_move_completion() -> Result<()> {
    let ole = Apartment::new()?;
    let scratch = Scratch::new()?;
    let source_dir = scratch.0.join("source");
    let copied = scratch.0.join("non-optimized destination");
    let moved = scratch.0.join("optimized destination");
    for path in [&source_dir, &copied, &moved] {
        fs::create_dir(path)?;
    }
    let names = ["原件 A.txt", "原件 B.txt"];
    let texts = ["原件 A 的唯一内容", "原件 B 的唯一内容"];
    let originals = names.map(|name| source_dir.join(name));
    let copied_paths = names.map(|name| (source_dir.join(name), copied.join(name)));
    let moved_paths = names.map(|name| (source_dir.join(name), moved.join(name)));
    for (source, value) in originals.iter().zip(texts) {
        fs::write(source, value)?;
    }
    let items = originals
        .iter()
        .map(|path| resolve(path))
        .collect::<Result<Vec<_>>>()?;
    let mut report = Vec::new();

    // A third-party receiver can use a real native copy and legitimately
    // send the unoptimized handoff. The receipt alone is not authority.
    let (data, allowed) = payload(&items)?;
    let sources = MoveSources::capture(&items)?;
    let copy = native_transfer(ole.0, &copied, &data, allowed, MK_CONTROL, DROPEFFECT_COPY)?;
    assert_eq!(copy, DROPEFFECT_COPY);
    for ((source, target), value) in copied_paths.iter().zip(texts) {
        assert_eq!(contents(source)?.as_deref(), Some(value));
        assert_eq!(contents(target)?.as_deref(), Some(value));
    }
    store_effect(&data, CFSTR_PERFORMEDDROPEFFECT, DROPEFFECT_MOVE)?;
    store_effect(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT, DROPEFFECT_MOVE)?;
    let pending = finish_drag(
        DRAGDROP_S_DROP,
        DROPEFFECT_MOVE,
        &data,
        allowed,
        Some(sources),
    );
    expect_incomplete(&pending, true);
    report.push(record(
        "non-optimized target asks source to delete; both copies retained",
        &data,
        DROPEFFECT_MOVE,
        pending,
        &copied_paths,
    )?);

    // Neither a single receipt bit, a forged pair, nor cancellation can
    // turn an untouched source into a successful move.
    let (data, allowed) = payload(&items)?;
    let incomplete = finish_drag(
        DRAGDROP_S_DROP,
        DROPEFFECT_MOVE,
        &data,
        allowed,
        Some(MoveSources::capture(&items)?),
    );
    expect_incomplete(&incomplete, true);
    report.push(record(
        "missing performed and logical receipts",
        &data,
        DROPEFFECT_MOVE,
        incomplete,
        &moved_paths,
    )?);
    store_effect(&data, CFSTR_PERFORMEDDROPEFFECT, DROPEFFECT_MOVE)?;
    store_effect(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT, DROPEFFECT_MOVE)?;
    let forged = finish_drag(
        DRAGDROP_S_DROP,
        DROPEFFECT_NONE,
        &data,
        allowed,
        Some(MoveSources::capture(&items)?),
    );
    expect_incomplete(&forged, true);
    report.push(record(
        "optimized receipts without an observed source change",
        &data,
        DROPEFFECT_NONE,
        forged,
        &moved_paths,
    )?);
    let cancelled = finish_drag(
        DRAGDROP_S_CANCEL,
        DROPEFFECT_MOVE,
        &data,
        allowed,
        Some(MoveSources::capture(&items)?),
    );
    assert_eq!(cancelled.as_ref().unwrap(), &DROPEFFECT_NONE);
    report.push(record(
        "cancel overrides all receipts",
        &data,
        DROPEFFECT_MOVE,
        cancelled,
        &moved_paths,
    )?);
    for ((source, target), value) in moved_paths.iter().zip(texts) {
        assert_eq!(contents(source)?.as_deref(), Some(value));
        assert_eq!(contents(target)?, None);
    }

    // A real folder target performs the entire optimized move itself.
    let (data, allowed) = payload(&items)?;
    let sources = MoveSources::capture(&items)?;
    let same_path_race = MoveSources::capture(&items)?;
    let immediate = native_transfer(ole.0, &moved, &data, allowed, MK_SHIFT, DROPEFFECT_MOVE)?;
    eprintln!(
        "native optimized receipts: immediate={immediate:?}, performed={:?}, logical={:?}",
        data::raw_effect(&data, CFSTR_PERFORMEDDROPEFFECT),
        data::raw_effect(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT)
    );
    let finished = finish_drag(DRAGDROP_S_DROP, immediate, &data, allowed, Some(sources));
    assert_eq!(finished.as_ref().unwrap(), &DROPEFFECT_MOVE);
    for ((source, target), value) in moved_paths.iter().zip(texts) {
        assert_eq!(contents(source)?, None);
        assert_eq!(contents(target)?.as_deref(), Some(value));
    }
    report.push(record(
        "native optimized move completed by the target",
        &data,
        immediate,
        finished,
        &moved_paths,
    )?);

    let replacement = "拖放后同路径的新文件，不得清理";
    fs::write(&originals[0], replacement)?;
    let replaced = finish_drag(
        DRAGDROP_S_DROP,
        immediate,
        &data,
        allowed,
        Some(same_path_race),
    );
    expect_incomplete(&replaced, false);
    assert_eq!(contents(&originals[0])?.as_deref(), Some(replacement));
    assert_eq!(contents(&originals[1])?, None);
    for ((_, target), value) in moved_paths.iter().zip(texts) {
        assert_eq!(contents(target)?.as_deref(), Some(value));
    }
    report.push(record(
        "replacement at old path survives late completion",
        &data,
        immediate,
        replaced,
        &moved_paths,
    )?);
    let evidence = crate::fixture::report_path(
        &Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
            .join("test/output/self-draw-desktop/native-ole-outbound-move-completion.json"),
    )?;
    fs::write(&evidence, serde_json::to_vec_pretty(&report)?)?;
    println!("OLE source completion evidence: {}", evidence.display());
    Ok(())
}
