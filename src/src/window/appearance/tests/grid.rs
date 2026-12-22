//! Drive the real settings pump on a non-input desktop. The icon layer is a
//! stock-image fixture; no Shell provider, clipboard or user preference path.
use super::*;
use crate::{fixture, model::IconSize, window::rename::tests::preview_items};
use desktop_settings::layout::controls::{CANCEL, GRID_LOOSE, GRID_WIDTH, LARGE, SAVE};
use std::{fs, path::Path};

const PITCH: Option<(u16, u16)> = Some((97, 112));

fn launch(root: &Path) -> AppResult<Window> {
    let mut items = vec![];
    for name in ["Mira", "春日", "Maps"] {
        let file = root.join(format!("{name}.txt"));
        fs::write(&file, name).map_err(|e| e.to_string())?;
        items.push(Item {
            name: name.into(),
            source: file.into(),
        });
    }
    let mut app = preview_items(items)?;
    app.0.settings = Session::fixture(root.to_owned());
    let mut s = app.state.borrow_mut();
    s.restore_appearance(&app.settings)?;
    for id in 0..s.items().len() {
        s.images.settle_fixture(id, 72)?;
        s.images.settle_fixture(id, 96)?;
    }
    drop(s);
    app.redraw();
    unsafe { UpdateWindow(app.hwnd) }.ok().map_err(error)?;
    Ok(app)
}

fn receipt(state: Rc<RefCell<State>>, done: Rc<Cell<bool>>, save: bool) -> EditorProbe {
    Box::new(move |hwnd| unsafe {
        if state.borrow().canvas.grid_motion.is_some() {
            EDITOR.set(Some(receipt(state, done, save)));
            return Ok(());
        }
        let owner = state.borrow().hwnd;
        UpdateWindow(owner).ok().map_err(error)?;
        let s = state.borrow();
        let draft = s.grid_preview.as_ref().ok_or("未绘制设置预览")?;
        if draft.grid_spacing() != PITCH
            || draft.icon_size() != Some(IconSize::Large)
            || s.desktop.grid_spacing().is_some()
            || s.desktop.icon_size().is_some()
            || s.desktop.can_apply(LayoutAction::Undo)
            || draft.frames() == s.desktop.frames()
        {
            return Err("设置预览污染了桌面或没有使用草稿".into());
        }
        drop(s);
        done.set(true);
        let button = GetDlgItem(Some(hwnd), if save { SAVE } else { CANCEL }).map_err(error)?;
        SendMessageW(button, BM_CLICK, None, None);
        Ok(())
    })
}

fn edit(app: &Window, save: bool) -> AppResult<()> {
    let revision = app.state.borrow().revision;
    let state = app.state.clone();
    let complete = Rc::new(Cell::new(false));
    let done = complete.clone();
    TICKS.set(0);
    EDITOR.set(Some(Box::new(move |hwnd| unsafe {
        for id in [GRID_LOOSE, LARGE] {
            SendMessageW(
                GetDlgItem(Some(hwnd), id).map_err(error)?,
                BM_CLICK,
                None,
                None,
            );
        }
        SendMessageW(
            GetDlgItem(Some(hwnd), GRID_WIDTH).map_err(error)?,
            WM_KEYDOWN,
            Some(WPARAM(VK_RIGHT.0 as usize)),
            None,
        );
        EDITOR.set(Some(receipt(state, done, save)));
        Ok(())
    })));
    unsafe {
        let owner = app.dialog_owner();
        let timer = SetTimer(Some(owner), 73, 35, Some(drive));
        assert_ne!(timer, 0);
        let result = app.show_settings(revision);
        KillTimer(Some(owner), timer).map_err(error)?;
        OBSERVED.take().ok_or("未看到网格设置")??;
        assert!(complete.get());
        assert!(app.state.borrow().grid_preview.is_none());
        result
    }
}

fn positions(d: &Desktop) -> Vec<Point> {
    let centers: Vec<_> = d.grid_centers().collect();
    (0..d.layout_items().len())
        .map(|id| {
            let p = d.icon_frame(id).icon.middle();
            assert!(centers.contains(&p));
            assert_eq!(d.hit(p), Some(id));
            p
        })
        .collect()
}

#[test]
fn modal_grid_preview_cancel_commit_undo_redo_and_reopen() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("grid-editor")?;
        println!("grid_fixture={}", root.display());
        let app = launch(&root)?;
        let original = positions(&app.state.borrow().desktop);
        let before = app.state.borrow_mut().canvas.dib.image();
        before.save(&root.join("initial.png"))?;
        edit(&app, false)?;
        let preview = app.state.borrow_mut().canvas.dib.image();
        preview.save(&root.join("preview.png"))?;
        assert!(preview.data != before.data);
        assert!(app.shelf_frame.get().is_none());
        assert_eq!(positions(&app.state.borrow().desktop), original);
        assert!(!app.state.borrow().desktop.can_apply(LayoutAction::Undo));
        assert_eq!(Session::fixture(root.clone()).current().grid_spacing, None);
        app.paint(None)?;
        assert!(app.state.borrow_mut().canvas.dib.image().data == before.data);
        edit(&app, true)?;
        app.paint(None)?;
        let committed = positions(&app.state.borrow().desktop);
        assert_ne!(committed, original);
        assert!(app.state.borrow_mut().canvas.dib.image().data == preview.data);
        let prefs = || Session::fixture(root.clone()).current();
        assert_eq!(
            (prefs().size, prefs().grid_spacing),
            (Some(IconSize::Large), PITCH)
        );
        app.arrange(LayoutAction::Undo)?;
        assert_eq!((prefs().size, prefs().grid_spacing), (None, None));
        assert_eq!(positions(&app.state.borrow().desktop), original);
        assert!(!app.state.borrow().desktop.can_apply(LayoutAction::Undo));
        app.arrange(LayoutAction::Redo)?;
        assert_eq!(positions(&app.state.borrow().desktop), committed);
        drop(app);
        let reopened = launch(&root)?;
        let s = reopened.state.borrow();
        assert_eq!(positions(&s.desktop), committed);
        assert_eq!(s.desktop.grid_spacing(), PITCH);
        assert!(!s.desktop.can_apply(LayoutAction::Undo));
        println!("initial={original:?} preview=commit=reopen={committed:?}");
        Ok(())
    })
}

#[test]
fn grid_preview_conflict_and_display_change_never_promote_a_draft() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("grid-conflict")?;
        let app = launch(&root)?;
        let original = positions(&app.state.borrow().desktop);
        let other = Appearance {
            grid_spacing: Some((84, 101)),
            ..Default::default()
        };
        Session::fixture(root.clone()).commit(other.clone())?;
        assert!(edit(&app, true).is_err());
        assert!(app.settings.current().grid_spacing.is_none());
        assert_eq!(positions(&app.state.borrow().desktop), original);
        let revision = app.state.borrow().revision;
        app.with_editor::<_, String>(|| {
            app.preview_grid(revision, &other)?;
            assert!(app.state.borrow().grid_preview.is_some());
            app.message(WM_DISPLAYCHANGE, WPARAM(0), LPARAM(0))?;
            assert!(app.state.borrow().grid_preview.is_none());
            assert!(app.preview_grid(revision, &other).is_err());
            Ok(())
        })?;
        assert!(app.check_operation(revision).is_err());
        let state = app.state.borrow();
        assert_eq!(positions(&state.desktop).len(), original.len());
        assert!(state.desktop.grid_spacing().is_none());
        assert!(!app.state.borrow().desktop.can_apply(LayoutAction::Undo));
        assert_eq!(Session::fixture(root).current(), other);
        app.check_error()
    })
}

#[test]
fn grid_motion_retargets_last_pixels_and_stops_without_a_board() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("grid-motion")?;
        let app = launch(&root)?;
        let mut state = app.state.borrow_mut();
        let original = positions(&state.desktop);
        let mut target = state.desktop.clone();
        target.set_grid_spacing(PITCH)?;
        let final_points = positions(&target);
        assert_ne!(original, final_points);
        state.canvas.transition_grid(&target, false);
        assert!(state.canvas.grid_motion.is_none());
        state.canvas.transition_grid(&target, true);
        let mut tween = target.frames();
        let motion = state.canvas.grid_motion.as_mut().unwrap();
        assert!(motion.advance(Instant::now() + Duration::from_millis(45)));
        motion.apply(&mut tween);
        let middle: Vec<_> = tween.iter().map(|f| f.icon.middle()).collect();
        assert_ne!(middle, original);
        assert_ne!(middle, final_points);
        state.grid_preview = Some(target);
        drop(state);
        app.paint(None)?;
        assert!(app.shelf_frame.get().is_some());
        {
            let mut s = app.state.borrow_mut();
            let State {
                canvas,
                desktop,
                grid_preview,
                ..
            } = &mut *s;
            *grid_preview = None;
            canvas.transition_grid(desktop, true);
            let mut returned = desktop.frames();
            let motion = canvas.grid_motion.as_mut().unwrap();
            motion.apply(&mut returned);
            assert_eq!(
                returned.iter().map(|f| f.icon.middle()).collect::<Vec<_>>(),
                middle
            );
            assert!(!motion.advance(Instant::now() + Duration::from_secs(1)));
        }
        std::thread::sleep(Duration::from_millis(180));
        app.advance_shelf();
        assert!(app.state.borrow().canvas.grid_motion.is_none());
        assert!(app.shelf_frame.get().is_none());
        assert_eq!(positions(&app.state.borrow().desktop), original);
        app.check_error()
    })
}
