//! Real surface command, editor controls and canvas on a private desktop.
//! The native picker is replaced by a generated PNG. Only stock resources
//! are used for the original folder; no Shell extensions or global input.
use super::*;
use crate::{model::Rect, pixels::Image, screens::Monitor};
use std::{
    fs,
    path::{Path, PathBuf},
};
use windows::Win32::System::Threading::GetCurrentThreadId;

enum Step {
    Apply(PathBuf),
    Cancel,
    Restore,
}

thread_local! {
    static PLAN: Cell<Option<Step>> = const { Cell::new(None) };
    static TICKS: Cell<u32> = const { Cell::new(0) };
    static RESULT: Cell<Option<AppResult<()>>> = const { Cell::new(None) };
}

unsafe extern "system" fn drive(owner: HWND, _: u32, _: usize, _: u32) {
    unsafe {
        TICKS.set(TICKS.get() + 1);
        if TICKS.get() > 150 {
            PostQuitMessage(1);
            return;
        }
        let Ok(dialog) = FindWindowW(w!("RustIconLayer.IconEditor"), None) else {
            return;
        };
        if GetWindowThreadProcessId(dialog, None) != GetCurrentThreadId()
            || GetWindow(dialog, GW_OWNER).ok() != Some(owner)
        {
            return;
        }
        let Some(step) = PLAN.take() else { return };
        let result = (|| -> AppResult<()> {
            let click = |id| -> AppResult<()> {
                let button = GetDlgItem(Some(dialog), id).map_err(error)?;
                if !IsWindowEnabled(button).as_bool() || !IsWindowVisible(button).as_bool() {
                    return Err(format!("图标编辑器按钮 {id} 不可用"));
                }
                SendMessageW(button, BM_CLICK, None, None);
                Ok(())
            };
            match step {
                Step::Cancel => click(IDCANCEL.0),
                Step::Apply(path) => {
                    crate::icon::editor::choose_fixture(dialog, path)?;
                    click(10)?;
                    SendMessageW(dialog, WM_MOUSEWHEEL, Some(WPARAM(120 << 16)), None);
                    click(IDOK.0)
                }
                Step::Restore => {
                    click(14)?;
                    click(IDOK.0)
                }
            }
        })();
        RESULT.set(Some(result));
        let _ = PostMessageW(Some(dialog), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

fn invoke(app: &Window, step: Step) -> AppResult<()> {
    PLAN.set(Some(step));
    TICKS.set(0);
    RESULT.set(None);
    let owner = app.dialog_owner();
    let timer = unsafe { SetTimer(Some(owner), 76, 35, Some(drive)) };
    if timer == 0 {
        return Err("无法启动编辑器检查".into());
    }
    let (dir, revision) = {
        let s = app.state.borrow();
        (s.root(), s.revision)
    };
    app.perform(Mode::Menu, || {
        app.execute(menu::Action::CustomizeIcon, &dir, revision)
    });
    unsafe { KillTimer(Some(owner), timer) }.map_err(error)?;
    if let Some(err) = app.last_error.take() {
        return Err(err);
    }
    assert_eq!(app.mode.get(), Mode::Idle);
    assert!(!app.state.borrow().settings_open);
    RESULT.take().ok_or("没有进入图标编辑器")?
}

fn open(root: &Path, path: &Path) -> AppResult<Window> {
    let app = Window::new(
        vec![Item {
            name: "旅行相册".into(),
            source: path.into(),
        }],
        false,
    )?;
    let mut images = Images::stock()?;
    images.replace(vec![app.state.borrow().bind(0)], &[None]);
    images.use_custom_icons(Ok(root.to_owned()));
    let old = std::mem::replace(&mut app.state.borrow_mut().images, images);
    drop(old);
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 340,
        bottom: 218,
    };
    app.resize(Layout {
        bounds,
        monitors: vec![Monitor {
            id: "icon-test".into(),
            dpi: 144,
            work: bounds,
        }],
    })?;
    app.state.borrow_mut().desktop.select_item(0);
    Ok(app)
}

fn capture(app: &Window, root: &Path, name: &str) -> AppResult<Vec<u32>> {
    let mut state = app.state.borrow_mut();
    let State {
        canvas,
        desktop,
        images,
        ..
    } = &mut *state;
    let frame = desktop.icon_frame(0);
    assert_eq!(frame.image_size, 72);
    images.settle_fixture(0, frame.image_size)?;
    canvas.draw(desktop, images, true)?;
    let image = canvas.dib.image();
    image.save(&root.join(format!("{name}.png")))?;
    Ok(image.data)
}

fn art(path: &Path) -> AppResult<()> {
    let mut data = vec![];
    for y in 0..256i32 {
        for x in -192..192i32 {
            data.push(if y > 180 - (x + 25).abs() / 3 {
                0xff162d4b
            } else if y > 86 + (x - 59).abs() {
                0xff297785
            } else if y > 112 + (x + 80).abs() / 2 {
                0xff20a7b4
            } else if (x + 12).pow(2) + (y - 92).pow(2) < 47 * 47 {
                0xfffff4c2
            } else {
                0xffff7a50 + (y as u32 / 2) * 0x0100
            });
        }
    }
    Image {
        w: 384,
        h: 256,
        data,
    }
    .save(path)
}

#[test]
fn custom_icon_editor_surface_roundtrip_at_144dpi() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = crate::fixture::fresh_dir("icon-roundtrip")?;
        println!("evidence: {}", crate::fixture::evidence(&root));
        let folder = root.join("desktop/旅行相册");
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let source = root.join("isolated-source.png");
        art(&source)?;
        let app = open(&root, &folder)?;
        let original = capture(&app, &root, "before")?;
        invoke(&app, Step::Cancel)?;
        assert!(!root.join("IconLayer/icons.bin").exists());
        invoke(&app, Step::Apply(source.clone()))?;
        let custom = capture(&app, &root, "applied")?;
        assert_ne!(original, custom);
        app.rescan(true)?;
        assert_eq!(custom, capture(&app, &root, "refreshed")?);
        {
            let mut s = app.state.borrow_mut();
            let State {
                canvas,
                images,
                desktop,
                ..
            } = &mut *s;
            let expected = images.preview_icon(0)?.1.ok_or("缺少自定义图标")?;
            for px in [48, 96] {
                images.settle_fixture(0, px)?;
                assert_eq!(
                    images.peek(0, px).data,
                    crate::icon::codec::crop(&expected, 0, 0, expected.w, px)?.data
                );
            }
            let p = Point { x: 56, y: 37 };
            desktop.down(p, Mods::default());
            desktop.move_to(Point { x: 211, y: 103 });
            assert!(desktop.dragging());
            canvas.draw(desktop, images, true)?;
            canvas.dib.image().save(&root.join("drag.png"))?;
            desktop.cancel();
        }
        let bytes = fs::read(root.join("IconLayer/icons.bin")).map_err(|e| e.to_string())?;
        assert!(!bytes.windows(19).any(|w| w == b"isolated-source.png"));
        drop(app);
        fs::rename(&source, root.join("source-unavailable")).map_err(|e| e.to_string())?;
        let renamed = folder.with_file_name("renamed");
        fs::rename(&folder, &renamed).map_err(|e| e.to_string())?;
        let app = open(&root, &renamed)?;
        assert_eq!(custom, capture(&app, &root, "restarted")?);
        invoke(&app, Step::Restore)?;
        assert_eq!(original, capture(&app, &root, "restored")?);
        assert!(fs::read_dir(&renamed).unwrap().next().is_none());
        Ok(())
    })
}
