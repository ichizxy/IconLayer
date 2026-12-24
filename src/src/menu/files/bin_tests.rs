use super::*;
use catalog::EMPTY_BIN;
use std::cell::Cell;
use windows::core::{HRESULT, PSTR, implement, w};

mod private;
mod proxy;

fn bin() -> Bound {
    Bound::item(format!("::{{{CLSID_RecycleBin:?}}}").into(), None)
}

fn request(item: &Bound) -> Request<'_> {
    Request {
        owner: HWND::default(),
        items: std::slice::from_ref(item),
        dir: item,
        layer: true,
        at: POINT::default(),
        keys: Mods::default(),
        mode: Mode::Native,
    }
}

fn view() -> Arrangement {
    Arrangement::default()
}

#[test]
fn only_one_live_namespace_bin() {
    let item = bin();
    let mut req = request(&item);
    assert!(bin_selected(&req, true));
    assert!(!bin_selected(&req, false));
    req.layer = false;
    assert!(!bin_selected(&req, true));
    req.layer = true;
    let mixed = [bin(), Bound::item("回收站".into(), None)];
    for items in [&mixed[..], &mixed[1..], &[]] {
        req.items = items;
        assert!(!bin_selected(&req, true));
    }
    for name in [
        "回收站.lnk",
        "::{645ff040-5081-101b-9f08-00aa002f954e}.lnk",
        "shell:RecycleBinFolder",
    ] {
        assert!(!bin_selected(
            &request(&Bound::item(name.into(), None)),
            true
        ));
    }
    crate::session::isolate();
    assert!(!bin_selected(&request(&item), true));
    assert!(probe::permit(Choice::EmptyBin).is_err());
}

// An inert provider with a mutable canonical verb. These tests own the
// HMENU and stop at the returned choice; no Shell command can be invoked.
#[implement(IContextMenu)]
struct Verbs(Rc<Cell<&'static str>>, Option<Box<dyn Fn()>>);
impl IContextMenu_Impl for Verbs_Impl {
    fn QueryContextMenu(&self, _: HMENU, _: u32, _: u32, _: u32, _: u32) -> HRESULT {
        E_NOTIMPL
    }
    fn InvokeCommand(&self, _: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetCommandString(
        &self,
        offset: usize,
        kind: u32,
        _: *const u32,
        text: PSTR,
        max: u32,
    ) -> windows::core::Result<()> {
        if let Some(callback) = &self.1 {
            callback();
        }
        let word = HSTRING::from(if offset == 2 { "open" } else { self.0.get() });
        if kind != GCS_VERBW || word.len() >= max as usize {
            return Err(E_NOTIMPL.into());
        }
        unsafe { std::ptr::copy_nonoverlapping(word.as_ptr(), text.0.cast(), word.len() + 1) };
        Ok(())
    }
}

fn popup(verb: &'static str) -> (Native, Rc<Cell<&'static str>>) {
    let verb = Rc::new(Cell::new(verb));
    let popup = Popup(unsafe { CreatePopupMenu().unwrap() });
    unsafe { AppendMenuW(popup.0, MF_STRING, FIRST as usize, w!("Empty")).unwrap() };
    let native = Native {
        popup,
        empty: None,
        layout: None,
        context: Verbs(verb.clone(), None).into(),
        desktop: None,
        preview: None,
        count: 2,
        flags: CMF_ITEMMENU,
    };
    (native, verb)
}

#[test]
fn native_close_rejects_transient_rebinding_and_reentrant_selection() -> AppResult<()> {
    use original::Selection;
    let (mut native, verb) = popup("open");
    let root = native.popup.0;
    let selection = Selection::new(&native, None)?;
    verb.set("delete");
    selection.selected(WPARAM(FIRST as _), LPARAM(root.0 as _));
    selection.closing(root);
    verb.set("open");
    selection.closed(root);
    assert!(selection.resolve(&native, FIRST).is_err());

    // Re-enter from GetCommandString with no selection RefCell borrowed.
    let active = Rc::new(RefCell::new(None::<std::rc::Weak<Selection>>));
    let callback = active.clone();
    native.context = Verbs(
        verb,
        Some(Box::new(move || {
            if let Some(selection) = callback.take().as_ref().and_then(std::rc::Weak::upgrade) {
                selection.selected(WPARAM(FIRST as _), LPARAM(root.0 as _));
            }
        })),
    )
    .into();
    let selection = Rc::new(Selection::new(&native, None)?);
    active.replace(Some(Rc::downgrade(&selection)));
    selection.selected(WPARAM(FIRST as _), LPARAM(root.0 as _));
    selection.closing(root);
    assert!(selection.resolve(&native, FIRST).is_err());
    Ok(())
}

#[test]
fn native_host_commands_require_the_real_management_branch() -> AppResult<()> {
    use original::{Pick, Selection};
    let (native, _) = popup("open");
    let submenu = desktop_submenu::Submenu::attach(native.popup.0)?;
    let mirror = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
    let id = 0x8604;
    let branch = unsafe { GetSubMenu(native.popup.0, GetMenuItemCount(Some(native.popup.0)) - 1) };
    unsafe { AppendMenuW(mirror.0, MF_STRING, id as _, w!("Exit")) }.map_err(error)?;
    for parent in [mirror.0, branch] {
        let selection = Selection::new(&native, Some(submenu))?;
        selection.selected(WPARAM(id as _), LPARAM(parent.0 as _));
        selection.closing(parent);
        let result = selection.resolve(&native, id);
        if parent == branch {
            assert!(matches!(result?, Pick::Host(Choice::ExitDesktop)));
        } else {
            assert!(result.is_err());
        }
    }
    Ok(())
}

#[test]
fn desktop_mirror_requires_the_current_stamp_through_close() -> AppResult<()> {
    use original::{Pick, Selection};
    let (native, _) = popup("open");
    let root = native.popup.0;
    let submenu = desktop_submenu::Submenu::attach(root)?;
    let branch = unsafe { GetSubMenu(root, GetMenuItemCount(Some(root)) - 1) };
    let id = unsafe { GetMenuItemID(branch, 0) };
    let stamp = layout::Lineage::snapshot(root)?.enabled_data[&id];
    let other = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
    desktop_submenu::Submenu::attach(other.0)?;
    let stale = layout::Lineage::snapshot(other.0)?.enabled_data[&id];
    assert_ne!(stamp, stale);

    let set = |menu, data| {
        let item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as _,
            fMask: MIIM_DATA,
            dwItemData: data,
            ..Default::default()
        };
        unsafe { SetMenuItemInfoW(menu, id, false, &item) }.map_err(error)
    };
    for case in ["valid", "stale", "display_changed", "source_changed"] {
        let mirror = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
        unsafe { AppendMenuW(mirror.0, MF_OWNERDRAW, id as _, None) }.map_err(error)?;
        set(mirror.0, if case == "stale" { stale } else { stamp })?;
        let selection = Selection::new(&native, Some(submenu))?;
        selection.selected(
            WPARAM(((MF_MOUSESELECT | MF_HILITE).0 << 16 | id) as _),
            LPARAM(mirror.0.0 as _),
        );
        selection.closing(mirror.0);
        if case == "display_changed" {
            set(mirror.0, stale)?;
        }
        selection.closed(mirror.0);
        drop(mirror);
        if case == "source_changed" {
            set(branch, stale)?;
        }
        let result = selection.resolve(&native, id);
        if case == "source_changed" {
            set(branch, stamp)?;
        }
        if case == "valid" {
            assert!(matches!(
                result?,
                Pick::Host(Choice::Application(Action::Settings))
            ));
        } else {
            assert!(result.is_err(), "{case}");
        }
    }
    Ok(())
}

#[test]
fn native_initialization_cannot_promote_an_untrusted_command() -> AppResult<()> {
    use original::Selection;
    let (native, verb) = popup("paste");
    let root = native.popup.0;
    unsafe {
        let _ = EnableMenuItem(root, FIRST, MF_GRAYED);
        let selection = Selection::new(&native, None)?;
        let _ = EnableMenuItem(root, FIRST, MF_ENABLED);
        selection.initialize(root, || Some(LRESULT(0)));
        assert!(selection.resolve(&native, FIRST).is_err());

        let child = CreatePopupMenu().map_err(error)?;
        AppendMenuW(root, MF_POPUP, child.0 as _, w!("Sub")).map_err(error)?;
        let selection = Selection::new(&native, None)?;
        let id = FIRST + 1;
        verb.set("empty");
        selection.initialize(child, || {
            AppendMenuW(child, MF_STRING, id as _, w!("Empty")).expect("append dynamic command");
            Some(LRESULT(0))
        });
        selection.selected(WPARAM(id as _), LPARAM(child.0 as _));
        selection.closing(child);
        assert!(selection.resolve(&native, id).is_err());
    }
    Ok(())
}

#[test]
fn closed_popup_ignores_late_hover_but_not_revocation() -> AppResult<()> {
    use original::{Pick, Selection};

    for round in 0..60 {
        let (native, _) = popup("refresh");
        let root = native.popup.0;
        let other = FIRST + 1;
        unsafe { AppendMenuW(root, MF_STRING, other as _, w!("Other")) }.map_err(error)?;
        let selection = Selection::new(&native, None)?;
        unsafe {
            RemoveMenu(root, FIRST, MF_BYCOMMAND).map_err(error)?;
            AppendMenuW(root, MF_OWNERDRAW, FIRST as _, None).map_err(error)?;
        }
        let hover = |id: u32| {
            selection.selected(
                WPARAM(((MF_MOUSESELECT | MF_HILITE).0 << 16 | id) as _),
                LPARAM(root.0 as _),
            )
        };
        hover(other);
        hover(FIRST);
        selection.closing(root);
        selection.closed(root);
        // A skin forwards a pending hover after UNINIT, before it destroys
        // the popup and returns the actual command from TrackPopupMenuEx.
        match round {
            0 => {
                hover(other);
                assert!(
                    selection.resolve(&native, other).is_err(),
                    "wrong returned ID"
                );
                continue;
            }
            1 => {
                let _ = unsafe { EnableMenuItem(root, FIRST, MF_GRAYED) };
                hover(other);
                unsafe { DestroyMenu(root) }.map_err(error)?;
                assert!(selection.resolve(&native, FIRST).is_err(), "disabled");
                continue;
            }
            2 => {
                selection.initialize(root, || Some(LRESULT(0)));
                hover(other);
                assert!(selection.resolve(&native, FIRST).is_err(), "reopened popup");
                continue;
            }
            3 => {
                selection.selected(
                    WPARAM(((MF_GRAYED.0 << 16) | FIRST) as _),
                    LPARAM(root.0 as _),
                );
                assert!(selection.resolve(&native, FIRST).is_err(), "revoked");
                continue;
            }
            _ => hover(if round % 2 == 0 { FIRST } else { other }),
        }
        unsafe { DestroyMenu(root) }.map_err(error)?;
        selection.selected(WPARAM(0xffff0000), LPARAM(0));
        let Pick::Shell(command) = selection.resolve(&native, FIRST)? else {
            panic!("expected provider command")
        };
        assert_eq!(command.offset, 0);
        assert_eq!(command.verb.as_deref(), Some("refresh"));
        command.verify(&native)?;
        assert!(selection.resolve(&native, FIRST).is_err());
    }

    Ok(())
}

#[test]
fn destroyed_popup_needs_a_matching_live_receipt() -> AppResult<()> {
    use original::{Pick, Selection};
    for case in [
        "refresh",
        "empty",
        "missing_close",
        "revoked",
        "changed",
        "wrong_id",
        "lost_token",
    ] {
        let empty = matches!(case, "empty" | "lost_token");
        let (mut native, verb) = popup(if empty { "empty" } else { "refresh" });
        let root = native.popup.0;
        let id = if empty {
            native.empty = catalog::EmptyBin::attach(&native, true)?;
            EMPTY_BIN
        } else {
            FIRST
        };
        let selection = Selection::new(&native, None)?;
        unsafe {
            // A skin takes over item data and destroys the tracked handle
            // after returning from the owner's WM_UNINITMENUPOPUP.
            RemoveMenu(root, id, MF_BYCOMMAND).map_err(error)?;
            if case == "lost_token" {
                AppendMenuW(root, MF_STRING, id as _, w!("Empty")).map_err(error)?;
            } else {
                AppendMenuW(root, MF_OWNERDRAW, id as _, None).map_err(error)?;
            }
            selection.selected(WPARAM(id as _), LPARAM(root.0 as _));
            if case != "missing_close" {
                selection.closing(root);
                if case == "revoked" {
                    let _ = EnableMenuItem(root, id, MF_GRAYED);
                }
                selection.closed(root);
            }
            DestroyMenu(root).map_err(error)?;
        }
        if case == "changed" {
            verb.set("delete");
        }
        let returned = if case == "wrong_id" { FIRST + 1 } else { id };
        let result = selection.resolve(&native, returned);
        match case {
            "refresh" => {
                let Pick::Shell(picked) = result? else {
                    panic!("expected Shell binding")
                };
                assert_eq!(picked.verb.as_deref(), Some("refresh"));
                picked.verify(&native)?;
                verb.set("delete");
                assert!(picked.verify(&native).is_err());
            }
            "empty" => {
                assert!(matches!(result?, Pick::Host(Choice::EmptyBin)));
                assert!(selection.resolve(&native, FIRST).is_err());
            }
            _ => assert!(result.is_err(), "{case}"),
        }
    }
    Ok(())
}

#[test]
fn empty_bin_reports_one_attempt_and_distinguishes_cancel_from_error() {
    for (hr, expected) in [
        (S_OK, "dispatched"),
        (ERROR_CANCELLED.to_hresult(), "cancelled"),
        (COPYENGINE_E_USER_CANCELLED, "cancelled"),
        (COPYENGINE_E_CANCELLED, "cancelled"),
        (E_ABORT, "cancelled"),
        (E_ACCESSDENIED, "failed_or_unknown"),
        (E_FAIL, "failed_or_unknown"),
    ] {
        let mut calls = 0;
        let mut report = Report::default();
        let result = report.invoke_empty(|| {
            calls += 1;
            hr.ok()
        });
        assert_eq!((calls, report.count), (1, 1));
        assert_eq!(report.outcome(result.is_ok()), expected);
        if expected == "failed_or_unknown" {
            assert_eq!(result.unwrap_err(), error(hr.into()));
        }
    }
}

#[test]
fn app_slot_uses_occupancy_even_when_shell_disagrees() -> AppResult<()> {
    let item = bin();
    let req = request(&item);
    let ops = Operations::new(req.owner, true)?;
    for (initial, occupied) in [(false, Some(true)), (true, Some(false)), (true, None)] {
        let (mut native, _) = popup("empty");
        if !initial {
            assert_ne!(
                unsafe { EnableMenuItem(native.popup.0, FIRST, MF_GRAYED) }.0,
                -1
            );
        }
        let (_, _, before) = read(&native)?;
        prepare_bin(&mut native, &req, &ops, || occupied)?;
        let policy = Policy::new(&req, &ops, view());
        let session = Session::attach(&native, &policy, false)?;
        assert_eq!(read(&native)?, (EMPTY_BIN, occupied == Some(true), before));
        assert!(session.resolve(&native, FIRST).is_err());
        let selected = session.resolve(&native, EMPTY_BIN);
        if occupied == Some(true) {
            assert_eq!(selected?, Some(Choice::EmptyBin));
        } else {
            assert!(selected.is_err());
        }
    }
    Ok(())
}

#[test]
fn empty_is_a_confirmed_intent_not_a_raw_offset() -> AppResult<()> {
    let (mut native, verb) = popup("Empty");
    let item = bin();
    let req = request(&item);
    let ops = Operations::new(req.owner, true)?;
    let policy = Policy::new(&req, &ops, view());
    prepare_bin(&mut native, &req, &ops, || Some(true))?;
    let session = Session::attach(&native, &policy, false)?;
    let root = native.popup.0;
    let select = |id| native.selected(id, Some(&session), None);
    assert_eq!(select(0)?, None);
    assert!(select(FIRST).is_err());
    assert_eq!(select(EMPTY_BIN)?, Some(Choice::EmptyBin));
    verify_empty(&native, &req, &ops, || Some(true))?;
    for changed in [None, Some(false)] {
        assert!(verify_empty(&native, &req, &ops, || changed).is_err());
    }
    let readonly = Operations::new(req.owner, false)?;
    assert!(verify_empty(&native, &req, &readonly, || panic!()).is_err());
    assert!(guard(&native, 0, &policy).is_err());
    verb.set("properties");
    assert!(select(EMPTY_BIN).is_err());
    assert!(select(FIRST).is_err() && guard(&native, 0, &policy).is_err());
    verb.set("empty");
    unsafe { SetMenuDefaultItem(root, EMPTY_BIN, 0) }.map_err(error)?;
    assert!(select(EMPTY_BIN).is_err());
    unsafe { SetMenuDefaultItem(root, u32::MAX, 0) }.map_err(error)?;
    assert_ne!(unsafe { EnableMenuItem(root, EMPTY_BIN, MF_GRAYED) }.0, -1);
    assert!(select(EMPTY_BIN).is_err());
    unsafe {
        RemoveMenu(root, EMPTY_BIN, MF_BYCOMMAND).map_err(error)?;
        AppendMenuW(root, MF_STRING, EMPTY_BIN as usize, w!("Empty")).map_err(error)?;
        assert!(select(EMPTY_BIN).is_err()); // No session token.
        RemoveMenu(root, EMPTY_BIN, MF_BYCOMMAND).map_err(error)?;
        let sub = CreatePopupMenu().map_err(error)?;
        AppendMenuW(root, MF_POPUP, sub.0 as usize, w!("Sub")).map_err(error)?;
        AppendMenuW(sub, MF_STRING, EMPTY_BIN as usize, w!("Empty")).map_err(error)?;
    }
    assert!(select(EMPTY_BIN).is_err());
    assert!(guard(&native, 0, &policy).is_err());
    Ok(())
}

#[test]
fn refuse_ambiguous_default_and_unauthorized_verbs() -> AppResult<()> {
    let item = bin();
    let req = request(&item);
    for case in [
        "default",
        "ambiguous",
        "nested_collision",
        "reserved_id",
        "denied",
        "emptyrecyclebin",
        "deletepermanently",
    ] {
        let (mut native, _) = popup(match case {
            "emptyrecyclebin" | "deletepermanently" => case,
            _ => "empty",
        });
        let root = native.popup.0;
        unsafe {
            match case {
                "default" => SetMenuDefaultItem(root, FIRST, 0).map_err(error)?,
                "nested_collision" | "reserved_id" => {
                    let sub = CreatePopupMenu().map_err(error)?;
                    AppendMenuW(root, MF_POPUP, sub.0 as usize, w!("Sub")).map_err(error)?;
                    let id = if case == "reserved_id" {
                        EMPTY_BIN
                    } else {
                        FIRST
                    };
                    AppendMenuW(sub, MF_STRING, id as usize, w!("Subitem")).map_err(error)?;
                }
                "ambiguous" => AppendMenuW(root, MF_STRING, (FIRST + 1) as usize, w!("Duplicate"))
                    .expect("duplicate"),
                _ => {}
            }
        }
        let ops = Operations::new(req.owner, case != "denied")?;
        prepare_bin(&mut native, &req, &ops, || {
            assert_ne!(case, "denied");
            Some(true)
        })?;
        assert!(native.empty.is_none(), "{case}");
        if !matches!(case, "emptyrecyclebin" | "deletepermanently") {
            let selection = original::Selection::new(&native, None)?;
            selection.selected(WPARAM(FIRST as _), LPARAM(root.0 as _));
            selection.closing(root);
            assert!(selection.resolve(&native, FIRST).is_err(), "{case}");
        }
        let policy = Policy::new(&req, &ops, view());
        let session = Session::attach(&native, &policy, false).expect(case);
        assert!(!layout::root_leaf(root, FIRST).unwrap_or(false), "{case}");
        assert_ne!(
            unsafe { GetMenuDefaultItem(root, 0, GMDI_USEDISABLED) },
            FIRST
        );
        assert!(session.resolve(&native, FIRST).is_err(), "{case}");
        assert!(session.resolve(&native, EMPTY_BIN).is_err(), "{case}");
        assert!(guard(&native, 0, &policy).is_err(), "{case}");
    }
    Ok(())
}

// Snapshot only the bin command, never the contents of the bin.
#[derive(Debug, PartialEq)]
struct Presentation {
    position: i32,
    label: String,
    bitmap: usize,
}

fn read(native: &Native) -> AppResult<(u32, bool, Presentation)> {
    let root = native.popup.0;
    let mut result = None;
    for position in 0..unsafe { GetMenuItemCount(Some(root)) } {
        let id = unsafe { GetMenuItemID(root, position) };
        if id != EMPTY_BIN
            && native
                .offset(id)
                .ok()
                .and_then(|o| catalog::verb(&native.context, o))
                != Some("empty")
        {
            continue;
        }
        assert!(result.is_none(), "duplicate empty command");
        let mut label = [0u16; 512];
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_STRING | MIIM_BITMAP | MIIM_STATE,
            cch: label.len() as u32,
            dwTypeData: windows::core::PWSTR(label.as_mut_ptr()),
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(root, position as u32, true, &mut info) }.map_err(error)?;
        let enabled = info.fState.0 & (MFS_DISABLED | MFS_GRAYED).0 == 0;
        result = Some((
            id,
            enabled,
            Presentation {
                position,
                label: String::from_utf16_lossy(&label[..info.cch as usize]),
                bitmap: info.hbmpItem.0 as usize,
            },
        ));
    }
    result.ok_or_else(|| "未发现清空回收站命令".into())
}

fn real_menu(mode: Mode, shift: bool, query: impl Fn() -> Option<bool>) -> AppResult<()> {
    let item = bin();
    let mut request = request(&item);
    request.mode = mode;
    request.keys.shift = shift;
    let context = shell::context(std::slice::from_ref(&item.source), None, request.owner)?;
    let mut native = Native::query(&request, context)?;
    let ops = Operations::new(request.owner, true)?;
    let (source, initial, before) = read(&native)?;
    let mut occupied = None;
    prepare_bin(&mut native, &request, &ops, || {
        occupied = query();
        occupied
    })?;
    // The unorganized native tracker has no file Session or layout groups.
    assert!(resolve_bin(&native, source).is_err());
    if occupied == Some(true) {
        assert_eq!(resolve_bin(&native, EMPTY_BIN)?, Some(Choice::EmptyBin));
        verify_empty(&native, &request, &ops, &query)?;
    } else {
        assert!(resolve_bin(&native, EMPTY_BIN).is_err());
    }
    let policy = Policy::new(&request, &ops, view());
    let expected = occupied == Some(true);
    if crate::menu::presenter::Style::for_mode(mode).is_some() {
        let catalog = Catalog::new(&request, &native, &policy)?;
        let mut rows = catalog.rows.iter().filter(|r| {
            r.command
                .is_some_and(|i| catalog.choices[i] == Choice::EmptyBin)
        });
        let row = rows.next().ok_or("自绘菜单缺少清空命令")?;
        assert!(rows.next().is_none());
        assert_eq!(row.label, before.label);
        assert_eq!(row.enabled, expected);
        assert!(row.accelerator.is_empty() && !row.icon.is_empty());
    }
    // Also covers the explicit "system menu" path from either presenter.
    let controls = Session::attach(&native, &policy, false)?;
    let group = manager::Group::attach(&native, &request, Some(&policy), false)?;
    let (id, enabled, after) = read(&native)?;
    println!(
        "mode={mode:?} shift={shift} occupied={occupied:?} source={source} shell_enabled={initial} mapped={id} enabled={enabled} label={:?} position={} has_bitmap={}",
        after.label,
        after.position,
        after.bitmap != 0
    );
    assert_eq!(after, before);
    assert_eq!((id, enabled), (EMPTY_BIN, expected));
    assert!(native.offset(id).is_err());
    assert!(guard(&native, native.offset(source)?, &policy).is_err());
    let select = |id| native.selected(id, Some(&controls), Some(group));
    assert!(select(source).is_err());
    assert_eq!(select(0)?, None);
    if expected {
        assert_eq!(select(id)?, Some(Choice::EmptyBin));
        verify_empty(&native, &request, &ops, query)?;
    } else {
        assert!(select(id).is_err());
        assert!(verify_empty(&native, &request, &ops, || Some(true)).is_err());
    }
    println!("intent_only={expected} original_offset_blocked=true popup_not_shown commands=0");
    Ok(())
}

#[test]
#[ignore = "read-only probe of this Windows installation's Recycle Bin menu"]
fn shell_bin_menu() -> AppResult<()> {
    let _sta = shell::Apartment::enter()?;
    real_menu(Mode::Native, false, shell::recycle::occupied)
}

#[test]
#[ignore = "read-only Shell menus with injected occupancy; no invocation"]
fn shell_bin_occupancy_matrix() -> AppResult<()> {
    let _sta = shell::Apartment::enter()?;
    for mode in Mode::ALL {
        for occupied in [Some(true), Some(false), None] {
            real_menu(mode, false, || occupied)?;
        }
    }
    real_menu(Mode::Native, true, || Some(true))?;
    Ok(())
}
