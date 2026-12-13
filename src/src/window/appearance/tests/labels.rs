//! The production settings command and preview HWND on a non-input desktop.
//! Only generated files, stock resources and the fixture's settings are used.
use super::*;
use crate::{
    check, fixture,
    icon::{self, Change},
    operations::Command,
    pixels::Dib,
    text::LabelFont,
    window::rename::tests::{check_label_actions, preview_items},
};
use std::{fs, path::Path};

#[derive(Clone, Copy)]
enum Edit {
    Face,
    Size,
    Toggle,
    Cancel,
}

fn edit(app: &Window, action: Edit) -> AppResult<()> {
    TICKS.set(0);
    EDITOR.set(Some(Box::new(move |hwnd| unsafe {
        let control = |id| GetDlgItem(Some(hwnd), id).map_err(error);
        let select = |id, index: usize| -> AppResult<()> {
            let combo = control(id)?;
            if !IsWindowEnabled(combo).as_bool()
                || SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None).0 < 0
            {
                return Err(format!("设置下拉框 {id} 无法选择 {index}"));
            }
            SendMessageW(
                hwnd,
                WM_COMMAND,
                Some(WPARAM(id as usize | (CBN_SELCHANGE as usize) << 16)),
                Some(LPARAM(combo.0 as isize)),
            );
            Ok(())
        };
        match action {
            Edit::Face => {
                let index = SendMessageW(
                    control(43)?,
                    CB_FINDSTRINGEXACT,
                    Some(WPARAM(usize::MAX)),
                    Some(LPARAM(w!("Consolas").0 as isize)),
                );
                if index.0 <= 0 {
                    return Err("未找到 Consolas".into());
                }
                select(43, index.0 as usize)?;
            }
            Edit::Size => select(44, usize::from(15 - crate::text::MIN_LABEL_PT + 1))?,
            Edit::Toggle => {
                SendMessageW(control(42)?, BM_CLICK, None, None);
            }
            Edit::Cancel => {
                select(43, 0)?;
                select(44, 0)?;
                SendMessageW(control(42)?, BM_CLICK, None, None);
                return PostMessageW(
                    Some(hwnd),
                    WM_KEYDOWN,
                    WPARAM(VK_ESCAPE.0 as usize),
                    LPARAM(1),
                )
                .map_err(error);
            }
        }
        SendMessageW(control(IDOK.0)?, BM_CLICK, None, None);
        Ok(())
    })));
    unsafe {
        let owner = app.dialog_owner();
        let timer = SetTimer(Some(owner), 72, 35, Some(drive));
        assert_ne!(timer, 0);
        SendMessageW(app.hwnd, tray::OPEN_SETTINGS, None, None);
        KillTimer(Some(owner), timer).map_err(error)?;
    }
    app.check_error()?;
    if let Some(e) = app.last_error.take() {
        return Err(e);
    }
    OBSERVED.take().ok_or("未看到设置窗口")?
}

fn launch(root: &Path, items: Vec<Item>, custom: Option<Change>) -> AppResult<Window> {
    let mut app = preview_items(items)?;
    app.0.tray = Some(tray::Tray::new(app.hwnd, tray::Purpose::Daily)?);
    app.0.settings = Session::fixture(root.to_owned());
    app.menu_mode.set(app.settings.current().mode);
    let mut s = app.state.borrow_mut();
    s.restore_appearance(&app.settings)?;
    s.images.use_custom_icons(Ok(root.to_owned()));
    if let Some(change) = custom {
        s.images.edit_icon(0, None, change)?;
    }
    assert!(s.images.preview_icon(0)?.1.is_some());
    for id in 0..2 {
        s.images.settle_fixture(id, 72)?;
    }
    drop(s);
    app.redraw();
    Ok(app)
}

const TOP: i32 = 16;
const WIDTH: i32 = 440;

fn capture(app: &Window, root: &Path, name: &str) -> AppResult<Vec<u32>> {
    // Flush invalidations, then copy the actual WM_PAINT buffer. Never
    // read screen pixels or explicitly force a fresh renderer here.
    unsafe { UpdateWindow(app.hwnd) }.ok().map_err(error)?;
    app.check_error()?;
    let s = app.state.borrow();
    let mut patch = Dib::new(WIDTH, 252)?;
    unsafe {
        BitBlt(
            patch.dc,
            0,
            0,
            patch.w,
            patch.h,
            Some(s.canvas.dib.dc),
            106,
            TOP,
            SRCCOPY,
        )
        .map_err(error)?;
    }
    let image = patch.image();
    image.save(&root.join(format!("{name}.png")))?;
    let frame = s
        .desktop
        .icon_frame(s.desktop.selection().next().unwrap_or(0));
    println!(
        "{name}: {:?}, visible={}, line_px={}, icon={:?}, label={:?}",
        s.desktop.label_font(),
        s.desktop.labels_visible(),
        frame.line_px,
        frame.icon,
        frame.label
    );
    Ok(image.data)
}

fn verify(app: &Window, root: &Path, font: &LabelFont, visible: bool) {
    let s = app.state.borrow();
    let saved = Session::fixture(root.to_owned()).current();
    assert_eq!(app.settings.current(), saved);
    assert_eq!((&saved.label_font, saved.show_labels), (font, visible));
    assert_eq!(
        (s.desktop.label_font(), s.desktop.labels_visible()),
        (font, visible)
    );
    let view = app.access_data().unwrap();
    assert_eq!(view.icons.len(), s.items.len());
    assert!(view.caption.is_none());
    for icon in view.icons {
        let frame = s.desktop.icon_frame(icon.index);
        assert_eq!(icon.name, s.items[icon.index].name);
        assert_eq!(icon.rect, if visible { frame.bounds } else { frame.icon });
        assert_eq!(!frame.lines.is_empty(), visible);
    }
}

#[test]
fn desktop_labels_round_trip_in_a_private_window() -> AppResult<()> {
    fixture::project_target()?;
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("desktop-labels")?;
        let dir = root.join("files");
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let mut items = Vec::new();
        for name in ["Mira", "春日"] {
            let path = dir.join(format!("{name}.txt"));
            fs::write(&path, name).map_err(|e| e.to_string())?;
            items.push(Item {
                name: name.into(),
                source: path.into(),
            });
        }
        println!("fixture={}", fixture::evidence(&root));
        let art = fixture::landscape(fixture::PHOTO);
        let square = icon::codec::crop(&art, 0, 0, art.w, icon::SIDE)?;
        let app = launch(&root, items.clone(), Some(Change::Replace(square)))?;
        let icons = |app: &Window| [0, 1].map(|id| app.state.borrow().desktop.icon_frame(id).icon);
        let original = icons(&app);
        let initial = capture(&app, &root, "01-default")?;
        edit(&app, Edit::Face)?;
        let mut font = LabelFont {
            family: Some("Consolas".into()),
            points: None,
        };
        verify(&app, &root, &font, true);
        assert_eq!(icons(&app), original);
        let face = capture(&app, &root, "02-face")?;
        assert!(face != initial);
        edit(&app, Edit::Size)?;
        font.points = Some(15);
        verify(&app, &root, &font, true);
        let sized = capture(&app, &root, "03-size")?;
        assert!(sized != face);
        let label = app.state.borrow().desktop.icon_frame(0).label;
        assert_eq!(icons(&app), original);

        edit(&app, Edit::Cancel)?;
        verify(&app, &root, &font, true);
        assert!(capture(&app, &root, "cancel")? == sized);
        edit(&app, Edit::Toggle)?;
        verify(&app, &root, &font, false);
        let hidden = capture(&app, &root, "04-hidden")?;
        assert!(hidden != sized);
        assert_eq!(icons(&app), original);
        fs::copy(
            root.join("IconLayer/settings.txt"),
            root.join("settings-hidden.txt"),
        )
        .map_err(|e| e.to_string())?;
        drop(app);
        let app = launch(&root, items, None)?;
        verify(&app, &root, &font, false);
        assert!(capture(&app, &root, "restart")? == hidden);
        edit(&app, Edit::Toggle)?;
        verify(&app, &root, &font, true);
        assert!(capture(&app, &root, "05-restored")? == sized);
        assert_eq!(icons(&app), original);
        println!(
            "PASS tray save / Esc / restart: hidden = fresh pixels; restored = selected font; UIA names and icon positions stable"
        );

        check_label_actions(&app, label, root.join("edit-visible.png"))?;
        edit(&app, Edit::Toggle)?;
        check_label_actions(&app, label, root.join("edit-hidden.png"))?;
        verify(&app, &root, &font, false);
        // The renamed path gets a fresh image request. This stock-only
        // fixture has no image worker: service that request synchronously.
        {
            let mut s = app.state.borrow_mut();
            let selected = s.desktop.selection().next().ok_or("改名后选择丢失")?;
            assert!(s.images.preview_icon(selected)?.1.is_some());
            s.images.settle_fixture(selected, 72)?;
        }
        let after = capture(&app, &root, "after-hidden-edit")?;
        let title = ((label.top - TOP) * WIDTH) as usize;
        assert!(after[title..] == hidden[title..]);
        assert_eq!(fs::read(dir.join("Nova.txt")).unwrap(), b"Mira");
        edit(&app, Edit::Toggle)?;
        let (folder, revision) = {
            let s = app.state.borrow();
            (s.root(), s.revision)
        };
        app.execute(menu::Action::File(Command::Undo), &folder, revision)?;
        assert_eq!(fs::read(dir.join("Mira.txt")).unwrap(), b"Mira");
        edit(&app, Edit::Toggle)?;
        println!(
            "PASS image open intent, visible second-click EDIT; hidden blank hit, F2 + Esc, menu rename + Enter, no residual text, show + file undo"
        );
        reflow(&app, &root, &dir, &font)?;
        app.check_error()
    })
}

fn reflow(app: &Window, root: &Path, dir: &Path, font: &LabelFont) -> AppResult<()> {
    // A rename can change enumeration order without moving the icon.
    let original = dir.join("Mira.txt");
    let id = app
        .state
        .borrow()
        .items
        .iter()
        .position(|item| item.source == original)
        .ok_or("改名撤销后没有找到样本")?;
    let icon = || app.state.borrow().desktop.icon_frame(id).icon;
    let start = icon();
    {
        let mut state = app.state.borrow_mut();
        state.desktop.down(
            Point {
                x: start.left + 36,
                y: start.top + 36,
            },
            Mods::default(),
        );
        state.layout_up(Point {
            x: start.left + 36,
            y: start.top + 202,
        });
    }
    let moved = icon();
    assert_ne!(moved, start);
    edit(app, Edit::Toggle)?;
    assert_eq!(icon(), moved);
    assert!(app.state.borrow().desktop.selection().eq([id]));
    app.arrange(LayoutAction::Undo)?;
    assert_eq!(icon(), start);
    verify(app, root, font, true);
    edit(app, Edit::Toggle)?;
    app.arrange(LayoutAction::Redo)?;
    assert_eq!(icon(), moved);
    fs::write(dir.join("third.txt"), b"third").map_err(|e| e.to_string())?;
    check::send_owned(app.hwnd, WM_KEYDOWN, VK_F5.0 as usize, 1);
    assert_eq!(app.state.borrow().items.len(), 3);
    assert_eq!(app.state.borrow().items[id].source, original);
    assert!(app.state.borrow().images.preview_icon(id)?.1.is_some());
    app.zoom(-120);
    assert_eq!(
        app.state.borrow().desktop.icon_size(),
        Some(crate::model::IconSize::Small)
    );
    app.arrange(LayoutAction::Visible)?;
    app.arrange(LayoutAction::Visible)?;
    let mut layout = app.state.borrow().layout.clone();
    layout.monitors[0].dpi = 168;
    app.resize(layout)?;
    verify(app, root, font, false);
    edit(app, Edit::Toggle)?;
    verify(app, root, font, true);
    println!("PASS selection, move, undo/redo, F5, custom image, zoom, icon visibility, new DPI");
    Ok(())
}
