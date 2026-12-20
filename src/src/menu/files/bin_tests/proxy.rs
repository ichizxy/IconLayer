//! Inert provider, private HMENUs and simulated confirmation only.
use super::*;
use original::{Pick, Selection};

const OPEN: u32 = FIRST + 2;

fn session() -> AppResult<(Native, Rc<Cell<&'static str>>, Selection)> {
    let (mut native, verb) = popup("empty");
    native.count = 3;
    unsafe { AppendMenuW(native.popup.0, MF_STRING, OPEN as _, w!("Open")) }.map_err(error)?;
    native.empty = catalog::EmptyBin::attach(&native, true)?;
    let selection = Selection::new(&native, None)?;
    Ok((native, verb, selection))
}

fn mirror() -> AppResult<Popup> {
    let display = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
    unsafe {
        AppendMenuW(display.0, MF_OWNERDRAW, OPEN as _, None).map_err(error)?;
        AppendMenuW(display.0, MF_OWNERDRAW, EMPTY_BIN as _, None).map_err(error)?;
    }
    Ok(display)
}

fn select(s: &Selection, menu: HMENU) {
    s.selected(WPARAM(EMPTY_BIN as _), LPARAM(menu.0 as _));
}

fn close(s: &Selection, menu: HMENU) {
    s.closing(menu);
    s.closed(menu);
}

#[test]
fn bin_safety_100_selections() -> AppResult<()> {
    let item = bin();
    let stale = Bound::item("invalid".into(), None);
    let req = request(&item);
    let live = Operations::new(req.owner, true)?;
    let denied = Operations::new(req.owner, false)?;
    for proxy in [false, true] {
        for case in [
            "empty",
            "disabled",
            "withdrawn",
            "dismissed",
            "denied",
            "stale",
            "success",
            "cancelled",
            "failed",
            "unknown",
        ] {
            let mut calls = 0;
            for _ in 0..5 {
                let (mut native, _) = popup("empty");
                let root = native.popup.0;
                native.count = 3;
                unsafe { AppendMenuW(root, MF_STRING, OPEN as _, w!("Open")) }.map_err(error)?;
                prepare_bin(&mut native, &req, &live, || Some(case != "empty"))?;
                assert_eq!(read(&native)?.1, case != "empty");
                let s = Selection::new(&native, None)?;
                let display = proxy.then(mirror).transpose()?;
                let menu = display.as_ref().map_or(root, |m| m.0);
                select(&s, menu);
                s.closing(menu);
                match case {
                    "withdrawn" => {
                        unsafe { RemoveMenu(menu, EMPTY_BIN, MF_BYCOMMAND) }.map_err(error)?
                    }
                    "disabled" => {
                        assert_ne!(unsafe { EnableMenuItem(menu, EMPTY_BIN, MF_GRAYED) }.0, -1)
                    }
                    _ => {}
                }
                s.closed(menu);
                drop(display);
                let target = request(if case == "stale" { &stale } else { &item });
                let ops = if case == "denied" { &denied } else { &live };
                let (hr, count, expected) = match case {
                    "success" => (S_OK, 1, "dispatched"),
                    "cancelled" => (E_ABORT, 1, "cancelled"),
                    "failed" => (E_ACCESSDENIED, 1, "failed_or_unknown"),
                    "unknown" => (E_FAIL, 1, "failed_or_unknown"),
                    "dismissed" => (S_OK, 0, "cancelled"),
                    _ => (S_OK, 0, "refused"),
                };
                let mut report = Report::default();
                let before = calls;
                let result = (|| -> AppResult<()> {
                    if case == "dismissed" {
                        assert_eq!(native.selected(0, None, None)?, None);
                        return Ok(());
                    }
                    let picked = s.resolve(&native, EMPTY_BIN);
                    assert_eq!(
                        picked.is_err(),
                        matches!(case, "empty" | "disabled" | "withdrawn")
                    );
                    assert!(matches!(picked?, Pick::Host(Choice::EmptyBin)));
                    verify_empty(&native, &target, ops, || Some(true))?;
                    report.invoke_empty(|| {
                        calls += 1;
                        hr.ok()
                    })
                })();
                assert_eq!((calls - before, report.count), (count, count), "{case}");
                assert_eq!(report.outcome(result.is_ok()), expected, "{case}");
                if case == "dismissed" {
                    continue;
                }
                assert!(s.resolve(&native, EMPTY_BIN).is_err(), "{case}");
            }
            println!("proxy={proxy} case={case} sessions=5 mock_calls={calls}");
        }
    }
    Ok(())
}

fn data(menu: HMENU, value: usize) -> AppResult<()> {
    let info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_DATA,
        dwItemData: value,
        ..Default::default()
    };
    unsafe { SetMenuItemInfoW(menu, EMPTY_BIN, false, &info) }.map_err(error)
}

#[test]
fn live_owner_draw_bin_root() -> AppResult<()> {
    let (native, _, s) = session()?;
    let root = native.popup.0;
    unsafe {
        RemoveMenu(root, EMPTY_BIN, MF_BYCOMMAND).map_err(error)?;
        AppendMenuW(root, MF_OWNERDRAW, EMPTY_BIN as _, None).map_err(error)?;
    }
    select(&s, root);
    close(&s, root);
    assert!(matches!(
        s.resolve(&native, EMPTY_BIN)?,
        Pick::Host(Choice::EmptyBin)
    ));
    Ok(())
}

#[test]
fn detached_bin_skin() -> AppResult<()> {
    for round in 0..60 {
        let (native, _, s) = session()?;
        let root = native.popup.0;
        let display = mirror()?;
        if round % 5 == 0 {
            unsafe { RemoveMenu(display.0, OPEN, MF_BYCOMMAND) }.map_err(error)?;
            data(display.0, native.empty.as_ref().unwrap().token())?;
        }
        select(&s, display.0);
        close(&s, display.0);
        s.selected(WPARAM(OPEN as _), LPARAM(display.0.0 as _));
        if round % 2 == 0 {
            drop(display);
        }
        if round % 3 == 0 {
            close(&s, root);
            unsafe { DestroyMenu(root) }.map_err(error)?;
        }
        assert!(matches!(
            s.resolve(&native, EMPTY_BIN)?,
            Pick::Host(Choice::EmptyBin)
        ));
        assert!(s.resolve(&native, EMPTY_BIN).is_err());
    }
    Ok(())
}

fn rebuild(root: HMENU) -> AppResult<HMENU> {
    let display = mirror()?;
    let child = display.0;
    unsafe {
        RemoveMenu(root, EMPTY_BIN, MF_BYCOMMAND).map_err(error)?;
        RemoveMenu(root, OPEN, MF_BYCOMMAND).map_err(error)?;
        AppendMenuW(root, MF_POPUP, child.0 as _, w!("Skin")).map_err(error)?;
    }
    std::mem::forget(display);
    Ok(child)
}

#[test]
fn rebuilt_bin_branch() -> AppResult<()> {
    let (native, _, s) = session()?;
    let child = rebuild(native.popup.0)?;
    select(&s, child);
    close(&s, child);
    assert!(matches!(
        s.resolve(&native, EMPTY_BIN)?,
        Pick::Host(Choice::EmptyBin)
    ));
    Ok(())
}

#[test]
fn token_mirror_still_needs_an_independent_rebuilt_branch_witness() -> AppResult<()> {
    for revoke in [false, true] {
        let (native, _, s) = session()?;
        let child = rebuild(native.popup.0)?;
        let display = mirror()?;
        data(display.0, native.empty.as_ref().unwrap().token())?;
        unsafe { RemoveMenu(display.0, OPEN, MF_BYCOMMAND) }.map_err(error)?;
        select(&s, display.0);
        close(&s, display.0);
        drop(display);
        if revoke {
            unsafe { RemoveMenu(child, OPEN, MF_BYCOMMAND) }.map_err(error)?;
        }
        let picked = s.resolve(&native, EMPTY_BIN);
        if revoke {
            assert!(picked.is_err());
        } else {
            assert!(matches!(picked?, Pick::Host(Choice::EmptyBin)));
        }
    }
    Ok(())
}

fn alias(menu: HMENU) -> AppResult<()> {
    unsafe { AppendMenuW(menu, MF_STRING, (FIRST + 1) as _, w!("Alias")) }.map_err(error)
}

#[test]
fn rebuilt_branch_rejects_an_empty_alias() -> AppResult<()> {
    let (native, _, s) = session()?;
    let child = rebuild(native.popup.0)?;
    alias(child)?;
    select(&s, child);
    close(&s, child);
    assert!(s.resolve(&native, EMPTY_BIN).is_err());
    Ok(())
}

#[test]
fn detached_empty_alias_revokes_before_destruction_and_on_return() -> AppResult<()> {
    for stage in ["select", "callback", "return"] {
        let (native, _, s) = session()?;
        let display = mirror()?;
        if stage == "select" {
            alias(display.0)?;
        }
        select(&s, display.0);
        s.closing(display.0);
        if stage == "callback" {
            alias(display.0)?;
        }
        s.closed(display.0);
        if stage == "return" {
            alias(display.0)?;
        } else {
            drop(display);
        }
        assert!(s.resolve(&native, EMPTY_BIN).is_err(), "{stage}");
    }
    Ok(())
}

#[test]
fn bin_post_callback_check_rejects_reentrant_selection() -> AppResult<()> {
    let (mut native, verb, _) = session()?;
    let display = mirror()?;
    let menu = display.0;
    let active = Rc::new(RefCell::new(None::<std::rc::Weak<Selection>>));
    let callback = active.clone();
    native.context = Verbs(
        verb,
        Some(Box::new(move || {
            if let Some(s) = callback.take().as_ref().and_then(std::rc::Weak::upgrade) {
                select(&s, menu);
            }
        })),
    )
    .into();
    let s = Rc::new(Selection::new(&native, None)?);
    select(&s, menu);
    s.closing(menu);
    active.replace(Some(Rc::downgrade(&s)));
    s.closed(menu);
    assert!(active.borrow().is_none());
    assert!(s.resolve(&native, EMPTY_BIN).is_err());
    Ok(())
}

#[test]
fn proxy_cannot_appropriate_or_restore_a_revoked_bin_slot() -> AppResult<()> {
    for case in [
        "single",
        "caption",
        "duplicate",
        "default",
        "source",
        "lost_peer",
        "replaced",
        "revoked",
        "source_revoked",
        "lost_token",
        "wrong_verb",
        "no_close",
        "wrong_return",
        "alias",
    ] {
        let (native, verb, s) = session()?;
        let root = native.popup.0;
        let display = mirror()?;
        let menu = display.0;
        unsafe {
            match case {
                "single" => RemoveMenu(menu, OPEN, MF_BYCOMMAND).map_err(error)?,
                "caption" => ModifyMenuW(menu, EMPTY_BIN, MF_STRING, EMPTY_BIN as _, w!("Empty"))
                    .map_err(error)?,
                "duplicate" => {
                    AppendMenuW(menu, MF_OWNERDRAW, EMPTY_BIN as _, None).map_err(error)?
                }
                "default" => SetMenuDefaultItem(menu, EMPTY_BIN, 0).map_err(error)?,
                "source" => AppendMenuW(menu, MF_OWNERDRAW, FIRST as _, None).map_err(error)?,
                _ => {}
            }
            select(&s, menu);
            if case != "no_close" {
                s.closing(menu);
                match case {
                    "lost_peer" => RemoveMenu(menu, OPEN, MF_BYCOMMAND).map_err(error)?,
                    "replaced" => data(menu, 123)?,
                    "revoked" => {
                        let _ = EnableMenuItem(menu, EMPTY_BIN, MF_GRAYED);
                    }
                    "source_revoked" => {
                        let _ = EnableMenuItem(root, EMPTY_BIN, MF_GRAYED);
                    }
                    "lost_token" => data(root, 0)?,
                    _ => {}
                }
                s.closed(menu);
                if case == "source_revoked" {
                    let _ = EnableMenuItem(root, EMPTY_BIN, MF_ENABLED);
                }
                drop(display);
            }
            if case == "alias" {
                AppendMenuW(root, MF_STRING, (FIRST + 1) as _, w!("Alias")).map_err(error)?;
            }
        }
        if case == "wrong_verb" {
            verb.set("delete");
        }
        let returned = if case == "wrong_return" {
            FIRST
        } else {
            EMPTY_BIN
        };
        assert!(s.resolve(&native, returned).is_err(), "{case}");
    }
    Ok(())
}
