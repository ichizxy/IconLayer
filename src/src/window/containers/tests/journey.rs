//! Drive the real More → editor path. Only the private window's normal
//! WM_PAINT may update the sampled pixels; never redraw a model in the test.
use super::*;
use crate::{
    pixels::Image,
    shelf::{Header, Material, Placement},
};
use std::path::{Path, PathBuf};

// Native control IDs in settings/containers/form.rs.
const NAME: i32 = 20;
const LIST: i32 = 31;
const APPEARANCE: i32 = 11;
const SOLID: i32 = 82;
const TRANSPARENCY: i32 = 90;
const TINT: i32 = 100;
const TITLES: i32 = 12;
const CLASSIC: i32 = 130;
const LEVELS: [i32; 4] = [0, 50, 100, 37];

fn preview(sample: Item) -> AppResult<Window> {
    let app = Window::new(vec![sample], false)?;
    let mut images = Images::stock()?;
    images.replace(vec![app.state.borrow().bind(0)], &[None]);
    app.state.borrow_mut().images = images;
    show_private(&app);
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 640,
        bottom: 320,
    };
    let mut s = app.state.borrow_mut();
    s.resize(Layout {
        bounds,
        monitors: vec![Monitor {
            id: "preview".into(),
            work: bounds,
            dpi: 96,
        }],
    })?;
    s.canvas.contrast = None;
    drop(s);
    app.redraw();
    Ok(app)
}

fn paint(hwnd: HWND, state: &RefCell<State>) -> AppResult<Image> {
    // Flush only the invalidation issued by the host (including previews).
    unsafe {
        let _ = UpdateWindow(hwnd);
    }
    let mut s = state.try_borrow_mut().map_err(|e| e.to_string())?;
    if (s.canvas.dib.w, s.canvas.dib.h) != (640, 320) {
        return Err("预览画布的尺寸发生变化".into());
    }
    Ok(s.canvas.dib.image())
}

fn sample(image: &Image) -> u32 {
    // Empty body, below the first row, clear of text, borders and shadow.
    image.data[(image.w * 196 + 222) as usize]
}

struct Drive {
    state: Rc<RefCell<State>>,
    root: PathBuf,
    save: bool,
    deadline: Instant,
    started: bool,
    failure: Option<String>,
    shots: Vec<(Workspace, Image)>,
}

thread_local! {
    static DRIVE: Cell<Option<Drive>> = const { Cell::new(None) };
}

fn key(hwnd: HWND, key: VIRTUAL_KEY) -> AppResult<()> {
    unsafe { PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(1)) }
        .map_err(error)
}

impl Drive {
    fn step(&mut self, owner: HWND) -> AppResult<()> {
        if Instant::now() >= self.deadline {
            return Err("收纳设置未按时完成".into());
        }
        let dialog = unsafe { GetActiveWindow() };
        if self.shots.len() == LEVELS.len()
            || unsafe { GetWindow(dialog, GW_OWNER) }.ok() != Some(owner)
            || !self.state.try_borrow().is_ok_and(|s| s.settings_open)
        {
            return Ok(());
        }
        let control = |id| unsafe {
            let h = GetDlgItem(Some(dialog), id).map_err(error)?;
            if !IsWindowVisible(h).as_bool() || !IsWindowEnabled(h).as_bool() {
                return Err(format!("收纳设置控件 {id} 不可用"));
            }
            Ok(h)
        };
        let click = |id| -> AppResult<()> {
            unsafe {
                SendMessageW(control(id)?, BM_CLICK, None, None);
            }
            Ok(())
        };
        let write = |id, value: &str| unsafe {
            SetWindowTextW(control(id)?, &HSTRING::from(value)).map_err(error)
        };
        // Yield to Dialog::run after each percentage. It previews outside the
        // control procedure; a synchronous series would only show the last one.
        if !self.started {
            write(NAME, "工作稿")?;
            click(LIST)?;
            click(TITLES)?;
            click(CLASSIC)?;
            click(APPEARANCE)?;
            click(SOLID)?;
            write(TINT, "#B7E6DD")?;
            write(TRANSPARENCY, &LEVELS[0].to_string())?;
            self.started = true;
            return Ok(());
        }
        let frame = paint(owner, &self.state)?;
        let ws = self.state.borrow().desktop.board.workspace().clone();
        if Store::isolated(&self.root)?.record().is_some() {
            return Err("预览提前写入了收纳记录".into());
        }
        if self.save {
            let n = LEVELS[self.shots.len()];
            frame.save(&self.root.join(format!("preview-{n}.png")))?;
        }
        self.shots.push((ws, frame));
        if let Some(n) = LEVELS.get(self.shots.len()) {
            write(TRANSPARENCY, &n.to_string())?;
            return Ok(());
        }
        if self.save {
            click(IDOK.0)?;
        } else {
            key(control(TRANSPARENCY)?, VK_ESCAPE)?;
        }
        Ok(())
    }
}

unsafe extern "system" fn drive(owner: HWND, _: u32, _: usize, _: u32) {
    let Some(mut plan) = DRIVE.take() else { return };
    if let Err(e) = plan.step(owner) {
        plan.failure = Some(e);
        unsafe {
            PostQuitMessage(1);
        }
    }
    DRIVE.set(Some(plan));
}

fn edit(app: &Window, root: &Path, save: bool, wallpaper: u32) -> AppResult<Workspace> {
    let mut expected = app.state.borrow().desktop.board.workspace().clone();
    let more = center(app.state.borrow().desktop.board.frames()[0].more.unwrap());
    send(app.hwnd, WM_LBUTTONDOWN, 1, more);
    assert!(app.state.borrow().desktop.board.capturing());
    // The first enabled panel command is “名称与外观…”.
    key(app.hwnd, VK_HOME)?;
    key(app.hwnd, VK_RETURN)?;
    DRIVE.set(Some(Drive {
        state: app.state.clone(),
        root: root.to_owned(),
        save,
        deadline: Instant::now() + Duration::from_secs(4),
        started: false,
        failure: None,
        shots: Vec::new(),
    }));
    let timer = unsafe { SetTimer(Some(app.hwnd), 0x73, 20, Some(drive)) };
    assert_ne!(timer, 0);
    send(app.hwnd, WM_LBUTTONUP, 0, more);
    unsafe { KillTimer(Some(app.hwnd), timer) }.map_err(error)?;
    let plan = DRIVE.take().unwrap();
    app.check_error()?;
    if let Some(err) = app.last_error.take() {
        return Err(err);
    }
    if let Some(err) = plan.failure {
        return Err(err);
    }
    assert!(!app.state.borrow().settings_open && app.mode.get() == Mode::Idle);
    assert_eq!(plan.shots.len(), LEVELS.len(), "未完成真实收纳设置预览");
    expected.rename(expected.panels[0].active, "工作稿")?;
    let style = &mut expected.panels[0].style;
    style.layout = Shape::List;
    style.header = Header::Classic;
    style.material = Material::Solid;
    style.tint = 0xb7e6dd;
    for (n, (actual, frame)) in LEVELS.into_iter().zip(&plan.shots) {
        expected.panels[0].style.transparency = n;
        assert_eq!(actual, &expected);
        let pixel = sample(frame);
        let alpha = ((100 - n) * 255 + 50) as u32 / 100;
        let color = crate::pixels::fade(0xffb7e6dd, alpha);
        assert_eq!(pixel, crate::pixels::over(wallpaper, color));
        println!("save={save} preview={n}% pixel={pixel:08x} disk=empty");
    }
    assert_eq!(Store::isolated(root)?.record(), save.then_some(&expected));
    if save {
        let committed = paint(app.hwnd, &app.state)?;
        assert!(
            committed.data == plan.shots.last().unwrap().1.data,
            "保存后画布与最终预览不同"
        );
    }
    Ok(expected)
}

#[test]
fn more_preview_escape_save_and_reopen() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("shelf-journey")?;
        println!("journey: {}", fixture::evidence(&root));
        let file = item(&root)?;
        let app = preview(file.clone())?;
        let wallpaper = sample(&paint(app.hwnd, &app.state)?);
        let place = |x, width| Placement {
            screen: "preview".into(),
            x,
            y: 32,
            width,
            height: 244,
        };
        let mut original = Workspace::default();
        let lower = original.create(Shape::Grid, "参考", place(32, 364))?;
        let active = original.add_tab(lower, "草稿")?;
        original.create(Shape::Grid, "归档", place(420, 188))?;
        original.move_items(
            app.state.borrow().desktop.layout_items(),
            &[0],
            Some(active),
            0,
        )?;
        app.state
            .borrow_mut()
            .install_test_shelf(&root, original.clone(), false)?;
        app.redraw();
        let before = paint(app.hwnd, &app.state)?;
        before.save(&root.join("before.png"))?;
        edit(&app, &root, false, wallpaper)?;
        assert_eq!(app.state.borrow().desktop.board.workspace(), &original);
        let cancelled = paint(app.hwnd, &app.state)?;
        assert!(cancelled.data == before.data, "Esc 没有还原原画布");
        assert!(!session(&mut app.state.borrow_mut().shelf)?.history().undo);
        cancelled.save(&root.join("cancelled.png"))?;

        let saved = edit(&app, &root, true, wallpaper)?;
        let verify = |app: &Window, expected: &Workspace| -> AppResult<Image> {
            let image = paint(app.hwnd, &app.state)?;
            assert_eq!(Store::isolated(&root)?.record(), Some(expected));
            let d = &app.state.borrow().desktop;
            assert_eq!(d.board.workspace(), expected);
            assert_eq!(d.board.owner(0), Some(active));
            assert_eq!(d.hit(center(d.icon_frame(0).icon)), Some(0));
            app.check_error()?;
            Ok(image)
        };
        let committed = verify(&app, &saved)?;
        assert_ne!(sample(&committed), sample(&before));
        let at = screen(app.hwnd, Point { x: 120, y: 56 })?;
        app.run_shelf_command(app.shelf_context(), Command::Undo, &[], at)?;
        assert!(verify(&app, &original)?.data == before.data);
        app.run_shelf_command(app.shelf_context(), Command::Redo, &[], at)?;
        assert!(verify(&app, &saved)?.data == committed.data);
        drop(app);

        let reopened = preview(file.clone())?;
        reopened
            .state
            .borrow_mut()
            .install_test_shelf(&root, Workspace::default(), false)?;
        reopened.redraw();
        let restored = verify(&reopened, &saved)?;
        assert!(restored.data == committed.data, "重开后画布与保存时不同");
        restored.save(&root.join("reopened.png"))?;
        assert_eq!(std::fs::read(Path::new(&file.source)).unwrap(), b"paper");
        println!(
            "escape=restored undo=restored redo=saved reopen=matched pixels=640x320 file=unchanged"
        );
        Ok(())
    })
}
