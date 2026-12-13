use super::*;
use windows::Win32::System::{
    DataExchange::RegisterClipboardFormatW,
    Memory::{GPTR, GlobalAlloc},
};

fn receipt_isolation(data: &IDataObject) -> AppResult<()> {
    let drag = data::outbound(data.clone())?;
    for key in [
        CFSTR_PERFORMEDDROPEFFECT,
        CFSTR_LOGICALPERFORMEDDROPEFFECT,
        CFSTR_PASTESUCCEEDED,
    ] {
        unsafe {
            let format = FORMATETC {
                cfFormat: RegisterClipboardFormatW(key) as u16,
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
                ..Default::default()
            };
            require!(format.cfFormat != 0 && data.QueryGetData(&format) != S_OK);
            let handle = GlobalAlloc(GPTR, size_of::<u32>()).map_err(shell::error)?;
            handle.0.cast::<u32>().write(DROPEFFECT_COPY.0);
            let mut medium = STGMEDIUM {
                tymed: format.tymed,
                u: STGMEDIUM_0 { hGlobal: handle },
                ..Default::default()
            };
            if let Err(e) = drag.SetData(&format, &medium, true) {
                ReleaseStgMedium(&mut medium);
                return Err(shell::error(e));
            }
            require!(drag.QueryGetData(&format) == S_OK && data.QueryGetData(&format) != S_OK);
        }
    }
    Ok(())
}

// Negotiate with the virtual object, then leave. Never enumerate the bin
// or call its Drop (even with a disposable source).
fn recycle_hover(probe: &Probe, data: &IDataObject) -> AppResult<()> {
    let name = unsafe {
        let bin: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)
                .map_err(shell::error)?;
        let name = bin
            .GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
            .map_err(shell::error)?;
        let path = OsString::from_wide(name.as_wide());
        CoTaskMemFree(Some(name.0.cast()));
        path
    };
    let effect = probe.enter(Path::new(&name), data, MK_LBUTTON)?;
    let recognized = probe
        .controller
        .0
        .incoming
        .borrow()
        .as_ref()
        .is_some_and(|hover| hover.over_bin());
    unsafe { probe.controller.0.target.DragLeave() }.map_err(shell::error)?;
    require!(recognized);
    println!("RecycleBin hover={effect:?} (no Drop)");
    require!(effect == DROPEFFECT_MOVE);
    Ok(())
}

pub(super) fn run(probe: &Probe, root: &Path, paths: &[OsString], log: &mut File) -> AppResult<()> {
    let c = &probe.controller;
    let target = &c.0.target;
    let hwnd = c.0.hwnd;
    let destination = folder(root, "must stay empty")?;
    let replaced = root.join("original folder");
    let empty = |p: &Path| -> AppResult<bool> { Ok(fs::read_dir(p).map_err(io)?.next().is_none()) };
    let different = shell::data_object(&paths[1..], hwnd)?;
    let data = shell::data_object(paths, hwnd)?;
    receipt_isolation(&data)?;
    record(
        log,
        "outbound",
        "Shell object retains three outcome formats away from source",
    )?;
    let unsupported = root.join("unknown.drop-fixture-7ca97470");
    fs::write(&unsupported, b"no handler").map_err(io)?;
    require!(probe.enter(&unsupported, &data, MK_LBUTTON)? == DROPEFFECT_NONE);
    require!(probe.release(&data, NONE)? == DROPEFFECT_NONE);
    require!(probe.enter(Path::new(&paths[0]), &data, MK_LBUTTON)? == DROPEFFECT_NONE);
    require!(probe.release(&data, NONE)? == DROPEFFECT_NONE);
    let plain: IDataObject =
        unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)?;
    require!(probe.enter(&destination, &plain, MK_LBUTTON)? == DROPEFFECT_NONE);
    require!(probe.release(&plain, NONE)? == DROPEFFECT_NONE);
    record(
        log,
        "reject",
        "unsupported target, self, empty data: no highlight/drop",
    )?;

    require!(probe.enter(&destination, &data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    require!(probe.release(&different, NONE)? == DROPEFFECT_NONE);
    set_paths(&plain, paths, hwnd)?;
    require!(files::Sources::read(&plain)?.selected(paths));
    require!(probe.enter(&destination, &plain, MK_LBUTTON | MK_CONTROL)? == DROPEFFECT_COPY);
    set_paths(&plain, &paths[1..], hwnd)?;
    require!(probe.release(&plain, MK_CONTROL)? == DROPEFFECT_NONE);
    require!(empty(&destination)?);
    record(
        log,
        "identity",
        "different IUnknown, changed CF_HDROP: refused",
    )?;

    require!(probe.enter(&destination, &data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    fs::rename(&destination, &replaced).map_err(io)?;
    fs::create_dir(&destination).map_err(io)?;
    require!(probe.over(MK_LBUTTON)? == DROPEFFECT_NONE);
    require!(probe.release(&data, NONE)? == DROPEFFECT_NONE);
    require!(empty(&destination)? && empty(&replaced)?);
    require!(probe.enter(&destination, &data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    probe.site.item.replace(Hit::Shell(replaced.clone().into()));
    require!(probe.release(&data, NONE)? == DROPEFFECT_NONE);
    require!(empty(&destination)? && empty(&replaced)?);
    record(
        log,
        "changed-target",
        "same path replaced, last hit changed: refused",
    )?;

    let shortcut = root.join("old-folder.lnk");
    link(&shortcut, &destination, None)?;
    require!(probe.enter(&shortcut, &data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    fs::rename(&destination, root.join("missing-target")).map_err(io)?;
    require!(probe.release(&data, NONE)? == DROPEFFECT_NONE);
    fs::create_dir(&destination).map_err(io)?;
    let mutable = root.join("replace.txt");
    let original = root.join("untouched.txt");
    fs::write(&mutable, b"initial").map_err(io)?;
    let drag = c.prepare(&[mutable.clone().into()], false)?;
    require!(probe.enter(&destination, &drag.data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    fs::rename(&mutable, &original).map_err(io)?;
    fs::write(&mutable, b"new").map_err(io)?;
    require!(unsafe { drag.source.QueryContinueDrag(false, NONE) } == DRAGDROP_S_CANCEL);
    require!(probe.release(&drag.data, NONE)? == DROPEFFECT_NONE);
    drop(drag);
    require!(empty(&destination)? && empty(&root.join("missing-target"))?);
    require!(
        fs::read(&mutable).map_err(io)? == b"new" && fs::read(&original).map_err(io)? == b"initial"
    );
    record(
        log,
        "stale",
        "shortcut target disappeared, source replaced: both refused",
    )?;
    let before = mutable.clone();
    let preserved = root.join("before-binding.txt");
    let previous = preserved.clone();
    probe.site.before_bind.replace(Some(Box::new(move || {
        if fs::rename(&before, previous).is_ok() {
            let _ = fs::write(before, b"during binding");
        }
    })));
    require!(c.prepare(&[mutable.clone().into()], false).is_err() && !c.active());
    require!(fs::read(&preserved).map_err(io)? == b"new");
    require!(fs::read(&mutable).map_err(io)? == b"during binding");
    record(
        log,
        "binding",
        "same name replaced after source capture, before Shell binding: refused",
    )?;

    let drag = c.prepare(paths, false)?;
    require!(probe.enter(&destination, &drag.data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    probe.site.available.set(false);
    require!(unsafe { drag.source.QueryContinueDrag(false, MK_LBUTTON) } == DRAGDROP_S_CANCEL);
    probe.site.available.set(true);
    require!(probe.release(&drag.data, NONE)? == DROPEFFECT_NONE);
    drop(drag);
    let drag = c.prepare(paths, false)?;
    probe.site.commit_allowed.set(false);
    require!(unsafe { drag.source.QueryContinueDrag(false, NONE) } == DRAGDROP_S_CANCEL);
    drop(drag);
    require!(probe.enter(&destination, &data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    require!(probe.release(&data, NONE)? == DROPEFFECT_NONE);
    probe.site.commit_allowed.set(true);
    let drag = c.prepare(paths, false)?;
    probe.site.layout_only.set(true);
    require!(probe.enter(&destination, &drag.data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    probe.site.commit_allowed.set(false);
    require!(probe.release(&drag.data, NONE)? == DROPEFFECT_NONE);
    drop(drag);
    probe.site.commit_allowed.set(true);
    probe.site.layout_only.set(false);
    require!(empty(&destination)? && probe.site.commits.get() == 0);
    record(
        log,
        "host-lease",
        "simulated host loss and final invalidation: no file or layout commit",
    )?;

    let drag = c.prepare(paths, false)?;
    require!(probe.enter(&destination, &different, MK_LBUTTON)? == DROPEFFECT_NONE);
    require!(probe.enter(&destination, &drag.data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    require!(probe.over(MK_LBUTTON | MK_CONTROL)? == DROPEFFECT_COPY);
    require!(probe.over(MK_LBUTTON | MODIFIERKEYS_FLAGS(MK_ALT))? == DROPEFFECT_LINK);
    unsafe {
        require!(drag.source.QueryContinueDrag(true, MK_LBUTTON) == DRAGDROP_S_CANCEL);
        target.DragLeave().map_err(shell::error)?;
    }
    require!(probe.release(&drag.data, NONE)? == DROPEFFECT_NONE);
    drop(drag);
    let drag = c.prepare(paths, false)?;
    require!(probe.enter(&destination, &drag.data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    c.cancel();
    require!(unsafe { drag.source.QueryContinueDrag(false, NONE) } == DRAGDROP_S_CANCEL);
    require!(probe.release(&drag.data, NONE)? == DROPEFFECT_NONE);
    drop(drag);
    probe.site.reenter.replace(Some(target.clone()));
    require!(probe.enter(&destination, &data, MK_LBUTTON)? == DROPEFFECT_NONE);
    require!(probe.release(&data, NONE)? == DROPEFFECT_NONE);
    require!(!c.active() && empty(&destination)? && empty(&replaced)?);
    require!(probe.site.commits.get() == 0);
    record(
        log,
        "cancel",
        "Esc, topology invalidation, nested DragLeave: no move",
    )?;

    probe.site.layout_only.set(true);
    c.check_layout(paths, ITEM)?;
    require!(probe.site.commits.get() == 1);
    probe.site.layout_only.set(false);
    record(
        log,
        "layout",
        "negative x, re-entry, duplicate Drop: one commit, no writes",
    )?;
    let other = Probe::new()?;
    let stale = other.controller.0.target.clone();
    let drag = other.controller.prepare(paths, false)?;
    require!(other.enter(&destination, &drag.data, MK_LBUTTON)? == DROPEFFECT_MOVE);
    other.controller.revoke();
    let pt = other.pt;
    drop(other);
    let mut effect = EFFECTS;
    unsafe {
        require!(drag.source.QueryContinueDrag(false, NONE) == DRAGDROP_S_CANCEL);
        stale
            .Drop(&drag.data, NONE, pt, &mut effect)
            .map_err(shell::error)?;
    }
    require!(effect == DROPEFFECT_NONE && empty(&destination)?);
    record(
        log,
        "revoke",
        "destroyed fixture: retained IDropSource and IDropTarget refused",
    )?;
    recycle_hover(probe, &data)?;
    record(
        log,
        "recycle-bin",
        "virtual Shell target: MOVE on DragEnter, DragLeave only",
    )
}
