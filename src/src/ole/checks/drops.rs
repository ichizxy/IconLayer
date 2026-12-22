//! Real OLE callbacks on a private desktop. No physical input, clipboard,
//! system recycle container, or application/extension launch.
use super::*;
use crate::{
    model::{LayoutAction, Mods, Rect},
    operations::Command,
    window::Window as SurfaceWindow,
};
use std::ffi::OsStr;
use windows::Win32::System::{DataExchange::RegisterClipboardFormatW, Memory::*};

mod shelf;

thread_local! {
    static BIN: RefCell<Option<Bound>> = const {RefCell::new(None)};
}

pub(in crate::ole) fn substitute(path: &OsStr) -> bool {
    crate::session::isolated()
        && BIN.with_borrow(|bin| {
            bin.as_ref()
                .is_some_and(|item| item.source == path && item.valid())
        })
}

fn center(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn local(
    app: &SurfaceWindow,
    keys: MODIFIERKEYS_FLAGS,
    release: MODIFIERKEYS_FLAGS,
    expected: DROPEFFECT,
) -> AppResult<Vec<Bound>> {
    local_effects(
        app,
        keys,
        release,
        (keys == release).then_some(expected),
        expected,
    )
}

fn local_effects(
    app: &SurfaceWindow,
    keys: MODIFIERKEYS_FLAGS,
    release: MODIFIERKEYS_FLAGS,
    hover: Option<DROPEFFECT>,
    expected: DROPEFFECT,
) -> AppResult<Vec<Bound>> {
    let client = Point {
        x: 3000 + 160 * app.state.borrow().items().len() as i32,
        y: 600,
    };
    let point = Point {
        x: client.x - 2560,
        y: client.y,
    };
    let (name, original, positions, auto) = {
        let mut state = app.state.borrow_mut();
        let name = state.items()[0].source.clone();
        let d = &mut state.desktop;
        let original = d.icon_frame(0).icon;
        d.select_item(0);
        d.down(center(original), Mods::default());
        d.move_to(point);
        let positions = d.copy_centers(point);
        (name, original, positions, d.view().auto)
    };
    let drag = app.controller.prepare(std::slice::from_ref(&name), false)?;
    let pt = screen(app.hwnd, client)?;
    let mut effect = drag.allowed;
    let target = &app.controller.0.target;
    unsafe {
        target
            .DragEnter(&drag.data, keys | MK_LBUTTON, pt, &mut effect)
            .map_err(shell::error)?;
        if let Some(hover) = hover {
            assert_eq!(effect, hover);
        }
        assert_eq!(
            drag.source.QueryContinueDrag(false, release),
            DRAGDROP_S_DROP
        );
        effect = drag.allowed;
        target
            .Drop(&drag.data, release, pt, &mut effect)
            .map_err(shell::error)?;
    }
    assert_eq!(effect, expected);
    assert!(
        app.controller
            .0
            .source
            .borrow()
            .as_ref()
            .unwrap()
            .finished_here
            .get()
    );
    drop(drag);
    let created = app.files.paste_targets();
    app.finish_drop()?;
    let s = app.state.borrow();
    // Auto-arrange sorts new rows by name; only a manual layout (or a
    // refusal) promises the original position, not a fixed sort index.
    assert_eq!(s.items()[0].source, name);
    if expected == DROPEFFECT_MOVE {
        assert!(created.is_empty());
        assert_eq!(center(s.desktop.icon_frame(0).icon), positions[0]);
        assert!(s.desktop.can_apply(LayoutAction::Undo));
    } else if !auto || expected == DROPEFFECT_NONE {
        assert_eq!(s.desktop.icon_frame(0).icon, original);
    }
    match expected {
        DROPEFFECT_NONE | DROPEFFECT_MOVE => assert!(created.is_empty()),
        DROPEFFECT_COPY | DROPEFFECT_LINK => {
            assert_eq!(created.len(), 1);
            let selected = s.desktop.selection().collect::<Vec<_>>();
            assert_eq!(selected.len(), 1);
            let id = selected[0];
            assert_eq!(s.items()[id].source, created[0].source);
            assert!(!s.desktop.can_apply(LayoutAction::Undo));
            if !auto {
                let pos = center(s.desktop.icon_frame(id).icon);
                assert_eq!(pos, positions[0]);
                assert!(pos.x > 0 && center(original).x < 0);
            }
            let path = Path::new(&created[0].source);
            if expected == DROPEFFECT_COPY {
                assert_eq!(fs::read(path).map_err(io)?, b"copy me");
            } else {
                verify_link_path(path, Path::new(&name))?;
            }
            assert!(app.files.history_kind(Command::Undo).is_some());
        }
        _ => unreachable!(),
    }
    assert_eq!(fs::read(&name).map_err(io)?, b"copy me");
    Ok(created)
}

#[test]
fn modified_blank_drop() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let root = fixture::fresh_dir("operations")?;
        let scope = Bound::directory(&root)?;
        let _guard = scope.lock_directory()?;
        let dir = folder(&root, "primary")?;
        fs::write(dir.join("a.txt"), b"copy me").map_err(io)?;
        fs::write(dir.join("b.txt"), b"stay still").map_err(io)?;
        let items = ["a.txt", "b.txt"].map(|name| crate::Item {
            name: name.into(),
            source: dir.join(name).into(),
        });
        let app = SurfaceWindow::new(items.into(), false)?;
        crate::check::operations::history_fixture(&app.files, &scope)?;
        seam::native_pair(&app, -2560, true)?;
        local(&app, MK_CONTROL, MK_CONTROL, DROPEFFECT_COPY)?;
        let history = app.files.history_kind(Command::Undo);
        local(&app, MK_CONTROL, NONE, DROPEFFECT_NONE)?;
        app.state.shell_drop(false);
        assert_eq!(app.files.history_kind(Command::Undo), history);
        let alt = MODIFIERKEYS_FLAGS(MK_ALT);
        local(&app, alt, alt, DROPEFFECT_LINK)?;
        app.state.borrow_mut().desktop.apply(LayoutAction::Auto)?;
        local(&app, NONE, NONE, DROPEFFECT_NONE)?;
        app.state.shell_drop(false);
        assert!(app.state.borrow().desktop.can_apply(LayoutAction::Undo));
        let both = MK_CONTROL | MK_SHIFT;
        local(&app, both, both, DROPEFFECT_LINK)?;
        let last = local(&app, MK_CONTROL, MK_CONTROL, DROPEFFECT_COPY)?;
        assert_eq!(fs::read_dir(&dir).map_err(io)?.count(), 6);
        let undo = app
            .files
            .execute(Command::Undo, &[], &scope, None, &|| Ok(()))?;
        assert_eq!(undo.completed, 1);
        assert!(!last[0].valid());
        assert_eq!(fs::read(dir.join("a.txt")).map_err(io)?, b"copy me");
        app.state.borrow_mut().desktop.apply(LayoutAction::Auto)?;
        local(&app, NONE, NONE, DROPEFFECT_MOVE)?;
        assert_eq!(fs::read_dir(&dir).map_err(io)?.count(), 5);
        println!(
            "Evidence: {} copy=2 links=2 cross_monitor=grid auto=true cancelled=history_preserved",
            fixture::evidence(&root)
        );
        app.check_error()
    })
}

#[derive(Debug, Clone, Copy)]
enum Owner {
    Surface,
    DailyTray,
}

fn stock_images(app: &SurfaceWindow) -> AppResult<()> {
    let mut stock = shell::Images::stock()?;
    let s = app.state.borrow();
    let rows = (0..s.items().len()).map(|id| s.bind(id)).collect();
    stock.replace(rows, &vec![None; s.items().len()]);
    drop(s);
    let worker = std::mem::replace(&mut app.state.borrow_mut().images, stock);
    drop(worker);
    Ok(())
}

// Interrupt the immutable selection after COM Drop, before its first write.
fn interrupted_copy(app: &SurfaceWindow, dir: &Path) -> AppResult<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_ESCAPE};
    let items = app.state.borrow().items().to_vec();
    let other = SurfaceWindow::new(items, false)?;
    stock_images(&other)?;
    let hwnd = app.hwnd;
    let foreign = other.hwnd;
    unsafe {
        let _ = ShowWindow(foreign, SW_SHOWNOACTIVATE);
    }
    for escape in [false, true] {
        app.files.next_drop_interrupt(move || unsafe {
            assert_eq!(GetFocus(), hwnd);
            if escape {
                crate::check::send_owned(hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize, 1);
            } else {
                let _ = SetFocus(Some(foreign));
                assert_eq!(GetFocus(), foreign);
            }
        });
        app.check_released_drop(|| {
            let result = local_effects(
                app,
                MK_CONTROL,
                MK_CONTROL,
                Some(DROPEFFECT_COPY),
                DROPEFFECT_NONE,
            );
            assert_eq!(result.err().as_deref(), Some("拖放已取消"));
            assert!(app.files.paste_targets().is_empty());
            assert_eq!(fs::read_dir(dir).map_err(io)?.count(), 2);
            Ok(())
        })?;
        unsafe {
            let _ = SetFocus(Some(hwnd));
            assert_eq!(GetFocus(), hwnd);
        }
    }
    println!("released_drop foreign_focus=cancel escape=cancel writes=0");
    other.check_error()
}

fn focused_drop(owner: Owner, progress: bool) -> AppResult<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let root = fixture::fresh_dir("operations")?;
        let scope = Bound::directory(&root)?;
        let _lock = scope.lock_directory()?;
        let dir = folder(&root, "primary")?;
        fs::write(dir.join("a.txt"), b"copy me").map_err(io)?;
        fs::write(dir.join("b.txt"), b"stay still").map_err(io)?;
        let items = ["a.txt", "b.txt"].map(|name| crate::Item {
            name: name.into(),
            source: dir.join(name).into(),
        });
        let app = match owner {
            Owner::Surface => SurfaceWindow::new(items.into(), false)?,
            Owner::DailyTray => SurfaceWindow::check_daily_drop(items.into())?,
        };
        stock_images(&app)?;
        crate::check::operations::history_fixture(&app.files, &scope)?;
        unsafe {
            let _ = ShowWindow(app.hwnd, SW_SHOW);
            let _ = SetFocus(Some(app.hwnd));
            assert_eq!(GetFocus(), app.hwnd);
        }
        seam::native_pair(&app, -2560, true)?;
        if matches!(owner, Owner::DailyTray) {
            interrupted_copy(&app, &dir)?;
        }
        println!(
            "focused_drop surface={:?} owner={:?}",
            app.hwnd, app.controller.0.dialog_owner
        );
        app.files.next_drop_modal(progress);
        app.check_released_drop(|| {
            local(&app, MK_CONTROL, MK_CONTROL, DROPEFFECT_COPY)?;
            Ok(())
        })?;
        println!(
            "Evidence: {} focused=true owner={owner:?} dialog={} dialog_focus=true copy=1",
            fixture::evidence(&root),
            if progress { "progress" } else { "confirmation" }
        );
        app.check_error()
    })
}

#[test]
fn focused_copy_progress() -> AppResult<()> {
    focused_drop(Owner::Surface, true)
}

#[test]
fn focused_copy_confirmation() -> AppResult<()> {
    focused_drop(Owner::Surface, false)
}

#[test]
fn daily_tray_copy_progress() -> AppResult<()> {
    focused_drop(Owner::DailyTray, true)
}

#[test]
fn daily_tray_copy_confirmation() -> AppResult<()> {
    focused_drop(Owner::DailyTray, false)
}

#[test]
fn partial_group_keeps_source_screen() -> AppResult<()> {
    use std::os::windows::fs::OpenOptionsExt;
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let root = fixture::fresh_dir("operations")?;
        let scope = Bound::directory(&root)?;
        let _lock = scope.lock_directory()?;
        let dir = folder(&root, "primary")?;
        let names = ["a.txt", "b.txt"].map(|s| dir.join(s).into_os_string());
        fs::write(&names[0], b"locked").map_err(io)?;
        fs::write(&names[1], b"copy B").map_err(io)?;
        let app = SurfaceWindow::new(
            names
                .iter()
                .map(|s| crate::Item {
                    name: Path::new(s)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    source: s.clone(),
                })
                .collect(),
            false,
        )?;
        crate::check::operations::history_fixture(&app.files, &scope)?;
        seam::native_pair(&app, -2560, true)?;
        let client = Point { x: 2500, y: 540 };
        let p = Point {
            x: client.x - 2560,
            y: client.y,
        };
        let projected = {
            let mut s = app.state.borrow_mut();
            let d = &mut s.desktop;
            d.select_item(0);
            d.set_selected(1, true);
            d.down(center(d.icon_frame(0).icon), Mods::default());
            d.move_to(p);
            d.copy_centers(p)
        };
        assert!(projected[0].x < 0 && projected[1].x > 0);
        let drag = app.controller.prepare(&names, false)?;
        let mut effect = drag.allowed;
        let pt = screen(app.hwnd, client)?;
        let target = &app.controller.0.target;
        unsafe {
            target
                .DragEnter(&drag.data, MK_LBUTTON | MK_CONTROL, pt, &mut effect)
                .map_err(shell::error)?;
            assert_eq!(effect, DROPEFFECT_COPY);
            // Metadata and identity remain available, but CopyFileEx cannot
            // read A. B still has its ordinary copy path.
            let _reader = File::options()
                .read(true)
                .share_mode(0)
                .open(&names[0])
                .map_err(io)?;
            assert_eq!(
                drag.source.QueryContinueDrag(false, MK_CONTROL),
                DRAGDROP_S_DROP
            );
            effect = drag.allowed;
            target
                .Drop(&drag.data, MK_CONTROL, pt, &mut effect)
                .map_err(shell::error)?;
        }
        drop(drag);
        assert_eq!(effect, DROPEFFECT_NONE);
        let results = app.files.indexed_paste_targets();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, 1);
        assert_eq!(fs::read(&results[0].1.source).map_err(io)?, b"copy B");
        assert!(app.finish_drop().is_err()); // private partial report
        let s = app.state.borrow();
        let selected = s.desktop.selection().collect::<Vec<_>>();
        assert_eq!(selected.len(), 1);
        let id = selected[0];
        assert_eq!(s.items()[id].source, results[0].1.source);
        assert_eq!(center(s.desktop.icon_frame(id).icon), projected[1]);
        println!(
            "Evidence: {} first=locked second=verified source_index=1 positions={projected:?}",
            fixture::evidence(&root)
        );
        Ok(())
    })
}

#[test]
fn reserve_batch_destinations_first() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let root = fixture::fresh_dir("operations")?;
        let _lock = Bound::directory(&root)?.lock_directory()?;
        let mut items = Vec::new();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            let path = root.join(name);
            fs::write(&path, b"item").map_err(io)?;
            items.push(crate::Item {
                name: name.into(),
                source: path.into(),
            });
        }
        let app = SurfaceWindow::new(items, false)?;
        let mut s = app.state.borrow_mut();
        let desktop = &mut s.desktop;
        desktop.arrange(&[0, 1, 2, 3])?;
        let points = desktop.grid_centers().take(5).collect::<Vec<_>>();
        let shown = |d: &crate::model::Desktop| {
            (0..4)
                .map(|id| center(d.icon_frame(id).icon))
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(desktop), points[..4]);
        desktop.place_created(&[(2, points[3]), (3, points[4])]);
        assert_eq!(shown(desktop), [points[0], points[1], points[3], points[4]]);
        assert_eq!(desktop.selection().collect::<Vec<_>>(), [2, 3]);
        desktop.place_created(&[(2, points[1]), (3, points[2])]);
        let positions = shown(desktop);
        assert_eq!(positions[..2], points[..2]);
        assert_eq!(positions[3], points[2]);
        assert!(!points[..3].contains(&positions[2]));
        println!("batch provisional=[3,4] exact=[4,5] blocked=[2,3] resolved=[nearest_vacancy,3]");
        Ok(())
    })
}

#[test]
fn private_right_menu_and_loss_of_focus() -> AppResult<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let root = fixture::fresh_dir("operations")?;
        let scope = Bound::directory(&root)?;
        let _lock = scope.lock_directory()?;
        let dir = folder(&root, "primary")?;
        let src = dir.join("a.txt");
        fs::write(&src, b"copy me").map_err(io)?;
        let names = [src.clone().into_os_string()];
        let app = SurfaceWindow::new(
            vec![crate::Item {
                name: "a.txt".into(),
                source: names[0].clone(),
            }],
            false,
        )?;
        crate::check::operations::history_fixture(&app.files, &scope)?;
        unsafe {
            let _ = ShowWindow(app.hwnd, SW_SHOW);
            let _ = SetFocus(Some(app.hwnd));
            assert_eq!(GetFocus(), app.hwnd);
        }
        let point = app
            .state
            .borrow()
            .desktop
            .grid_centers()
            .nth(3)
            .ok_or("缺少空格")?;
        let pt = screen(app.hwnd, point)?;
        let begin = || {
            let mut s = app.state.borrow_mut();
            let d = &mut s.desktop;
            d.right_down(center(d.icon_frame(0).icon));
            d.move_to(point);
            drop(s);
            app.controller.prepare(&names, true)
        };
        app.check_released_drop(|| {
            let drag = begin()?;
            unsafe {
                let _ = SetFocus(None);
                assert_eq!(
                    drag.source.QueryContinueDrag(false, NONE),
                    DRAGDROP_S_CANCEL
                );
                let _ = SetFocus(Some(app.hwnd));
                assert_eq!(GetFocus(), app.hwnd);
            }
            assert!(!app.state.borrow().desktop.dragging());
            Ok(())
        })?;
        let target = &app.controller.0.target;
        for (sequence, expected) in [
            (&[VK_ESCAPE][..], DROPEFFECT_NONE),
            (&[VK_DOWN, VK_DOWN, VK_RETURN][..], DROPEFFECT_COPY),
        ] {
            app.check_released_drop(|| {
                let drag = begin()?;
                let mut effect = drag.allowed;
                unsafe {
                    target
                        .DragEnter(&drag.data, MK_RBUTTON, pt, &mut effect)
                        .map_err(shell::error)?;
                    assert_eq!(effect, DROPEFFECT_MOVE);
                    assert_eq!(drag.source.QueryContinueDrag(false, NONE), DRAGDROP_S_DROP);
                    // Private HWND queue only. Neither physical input nor a
                    // keyboard-state array is used to drive TrackPopupMenu.
                    for key in sequence {
                        PostMessageW(
                            Some(app.hwnd),
                            WM_KEYDOWN,
                            WPARAM(key.0 as usize),
                            LPARAM(1),
                        )
                        .map_err(shell::error)?;
                    }
                    effect = drag.allowed;
                    target
                        .Drop(&drag.data, NONE, pt, &mut effect)
                        .map_err(shell::error)?;
                }
                assert_eq!(effect, expected);
                drop(drag);
                let targets = app.files.paste_targets();
                app.finish_drop()?;
                if expected == DROPEFFECT_COPY {
                    assert_eq!(targets.len(), 1);
                    assert_eq!(fs::read(&targets[0].source).map_err(io)?, b"copy me");
                } else {
                    assert!(targets.is_empty());
                    assert_eq!(fs::read_dir(&dir).map_err(io)?.count(), 1);
                }
                Ok(())
            })?;
        }
        assert_eq!(fs::read(&src).map_err(io)?, b"copy me");
        println!(
            "Evidence: {} focus_loss=cancel right_menu=cancel,copy",
            fixture::evidence(&root)
        );
        app.check_error()
    })
}

struct Bin {
    app: SurfaceWindow,
    bucket: Bound,
    confirm: Cell<bool>,
    prompts: Cell<usize>,
    writes: Cell<usize>,
    change: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl Host for Bin {
    fn available(&self) -> bool {
        self.app.state.available()
    }
    fn hit(&self, _: Point, internal: bool) -> Hit {
        assert!(!internal);
        Hit::Shell(self.bucket.source.clone())
    }
    fn feedback(&self, _: Option<Point>, _: bool) {}
    fn commit(&self, _: Point, _: &Hit, _: &[OsString]) -> bool {
        unreachable!()
    }
    fn can_recycle(&self, external: Option<&[Bound]>, permanent: bool) -> bool {
        assert!(!permanent);
        let items = external.unwrap();
        self.app
            .files
            .available(Command::Recycle, items, &self.bucket)
    }
    fn confirm_recycle(&self, items: &[Bound]) -> bool {
        self.prompts.set(self.prompts.get() + 1);
        assert!(!self.app.files.confirm_recycle_drop(items));
        if let Some(change) = self.change.take() {
            change();
        }
        self.confirm.get()
    }
    fn recycle(
        &self,
        names: &[OsString],
        external: Option<&[Bound]>,
        permanent: bool,
        alive: &dyn Fn() -> bool,
    ) -> bool {
        assert!(!permanent);
        self.writes.set(self.writes.get() + 1);
        self.app.check_bin_drop(names, external.unwrap(), alive)
    }
    fn shell_drop(&self, _: bool) {
        unreachable!()
    }
    fn drag_image(&self) -> Option<(Image, Point)> {
        None
    }
}

fn receipt(data: &IDataObject) -> AppResult<Option<u32>> {
    unsafe {
        let fmt = |name| FORMATETC {
            cfFormat: RegisterClipboardFormatW(name) as u16,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        for key in [
            CFSTR_TARGETCLSID,
            CFSTR_PASTESUCCEEDED,
            CFSTR_LOGICALPERFORMEDDROPEFFECT,
        ] {
            assert_ne!(data.QueryGetData(&fmt(key)), S_OK);
        }
        let format = fmt(CFSTR_PERFORMEDDROPEFFECT);
        if data.QueryGetData(&format) != S_OK {
            return Ok(None);
        }
        let mut medium = data.GetData(&format).map_err(shell::error)?;
        let handle = medium.u.hGlobal;
        let ptr = GlobalLock(handle).cast::<u32>();
        let value = (!ptr.is_null() && GlobalSize(handle) >= 4).then(|| ptr.read_unaligned());
        if !ptr.is_null() {
            let _ = GlobalUnlock(handle);
        }
        ReleaseStgMedium(&mut medium);
        Ok(value)
    }
}

#[test]
fn external_recycle_receipt() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let root = fixture::fresh_dir("operations")?;
        let scope = Bound::directory(&root)?;
        let _guard = scope.lock_directory()?;
        let dir = folder(&root, "desktop")?;
        let seed = dir.join("seed.txt");
        fs::write(&seed, b"seed").map_err(io)?;
        let app = SurfaceWindow::new(
            vec![crate::Item {
                name: "seed".into(),
                source: seed.into(),
            }],
            false,
        )?;
        let hwnd = app.hwnd;
        crate::check::operations::history_fixture(&app.files, &scope)?;
        let bucket = Bound::directory(&root.join("回收"))?;
        BIN.set(Some(bucket.clone()));
        app.controller.revoke();
        let host = Rc::new(Bin {
            app,
            bucket,
            confirm: Cell::new(false),
            prompts: Cell::new(0),
            writes: Cell::new(0),
            change: Default::default(),
        });
        let controller = Controller::new(hwnd, host.clone())?;
        let pt = screen(hwnd, ITEM)?;
        let test = |data: &IDataObject, other: &IDataObject, keys, hover| -> AppResult<()> {
            let target = &controller.0.target;
            let mut effect = EFFECTS;
            unsafe {
                target
                    .DragEnter(data, MK_LBUTTON | keys, pt, &mut effect)
                    .map_err(shell::error)?;
                assert_eq!(effect, hover);
                effect = EFFECTS;
                target
                    .Drop(other, keys, pt, &mut effect)
                    .map_err(shell::error)?;
            }
            assert_eq!(effect, DROPEFFECT_NONE);
            assert!(!controller.active());
            Ok(())
        };
        let src = root.join("witness.txt");
        let bin_path = root.join("回收").join("witness.txt");
        fs::write(&src, b"original").map_err(io)?;
        let names = [src.clone().into_os_string()];
        let offer = || data::outbound(shell::data_object(&names, hwnd)?);
        let data = offer()?;
        let plain = unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)?;
        set_paths(&plain, &names, hwnd)?;
        test(&plain, &plain, NONE, DROPEFFECT_NONE)?;
        for keys in [MK_SHIFT, MK_CONTROL, MODIFIERKEYS_FLAGS(MK_ALT)] {
            test(&data, &data, keys, DROPEFFECT_NONE)?;
        }
        test(&data, &offer()?, NONE, DROPEFFECT_MOVE)?;
        assert_eq!(host.prompts.get(), 0);
        test(&data, &data, NONE, DROPEFFECT_MOVE)?;
        assert_eq!(host.prompts.get(), 1);
        assert_eq!(receipt(&data)?, None);
        assert_eq!(fs::read(&src).map_err(io)?, b"original");
        host.confirm.set(true);
        let before = root.join("preserved.txt");
        let replaced = src.clone();
        let saved = before.clone();
        host.change.replace(Some(Box::new(move || {
            fs::rename(&replaced, &saved).unwrap();
            fs::write(&replaced, b"replacement").unwrap();
        })));
        test(&data, &data, NONE, DROPEFFECT_MOVE)?;
        assert_eq!(host.writes.get(), 0);
        assert_eq!(fs::read(&src).map_err(io)?, b"replacement");
        assert_eq!(fs::read(&before).map_err(io)?, b"original");
        assert!(!bin_path.try_exists().map_err(io)?);
        let fresh = offer()?;
        let sources = files::Sources::read(&fresh)?;
        assert!(!sources.shell_changed(DROPEFFECT_NONE, true));
        test(&fresh, &fresh, NONE, DROPEFFECT_MOVE)?;
        assert!(sources.shell_changed(DROPEFFECT_NONE, true));
        assert!(!sources.shell_changed(DROPEFFECT_NONE, false));
        assert_eq!(host.writes.get(), 1);
        assert_eq!(receipt(&fresh)?, Some(DROPEFFECT_NONE.0));
        assert_eq!(fs::read(&bin_path).map_err(io)?, b"replacement");
        assert!(!src.try_exists().map_err(io)?);
        assert_eq!(
            host.app.files.history_kind(Command::Undo),
            Some(Command::Recycle)
        );
        let undo = host
            .app
            .files
            .execute(Command::Undo, &[], &scope, None, &|| Ok(()))?;
        assert_eq!(undo.completed, 1);
        assert_eq!(fs::read(&src).map_err(io)?, b"replacement");
        println!(
            "Evidence: {} external_bin=substitute prompts={} committed=1 performed=NONE returned=NONE undo=restored",
            fixture::evidence(&root),
            host.prompts.get()
        );
        controller.revoke();
        BIN.take();
        host.app.check_error()
    })
}
