use super::*;
use crate::{
    check,
    command::Action,
    fixture,
    screens::Monitor,
    shelf::{Placement, Workspace},
};
use std::fs;

fn send(hwnd: HWND, msg: u32, flags: usize, p: Point) {
    let packed = p.x as u16 as u32 | ((p.y as u16 as u32) << 16);
    check::send_owned(hwnd, msg, flags, packed as isize);
}
fn click(hwnd: HWND, p: Point, double: bool) {
    send(
        hwnd,
        if double {
            WM_LBUTTONDBLCLK
        } else {
            WM_LBUTTONDOWN
        },
        1,
        p,
    );
    send(hwnd, WM_LBUTTONUP, 0, p);
}

fn paint(app: &Surface) -> AppResult<()> {
    let mut s = app.state.borrow_mut();
    s.project_directories();
    let State {
        canvas,
        desktop,
        images,
        ..
    } = &mut *s;
    canvas.draw(desktop, images, true)
}

fn wait(app: &Surface, tab: TabId, count: usize) -> AppResult<()> {
    let until = Instant::now() + Duration::from_secs(7);
    loop {
        app.refresh_directories();
        paint(app)?;
        let s = app.state.borrow();
        let page = &s.browser.pages[&tab];
        if page.order.len() == count && page.data.is_some() {
            return Ok(());
        }
        assert!(
            Instant::now() < until,
            "expected {count}, found {}, {:?} {:?}",
            page.order.len(),
            page.error,
            page.current
        );
        drop(s);
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn ordinary_folder_opens_in_place_and_back_reveals_its_original_member() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("browse-tabs")?;
        let dir = root.join("项目");
        fs::create_dir_all(dir.join("设计稿")).unwrap();
        fs::write(dir.join("说明.txt"), b"hello").unwrap();
        let app = Window::new(
            vec![Item {
                name: "项目".into(),
                source: dir.clone().into(),
            }],
            false,
        )?;
        let tab = {
            let mut s = app.state.borrow_mut();
            let mut ws = Workspace::default();
            let bounds = Rect {
                left: 0,
                top: 0,
                right: 960,
                bottom: 600,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "main".into(),
                    work: bounds,
                    dpi: 96,
                }],
            })?;
            let m = &s.layout.monitors[0];
            let panel = ws.create(
                Shape::Grid,
                "工作",
                Placement {
                    screen: m.id.clone(),
                    x: 30,
                    y: 40,
                    width: 520,
                    height: 340,
                },
            )?;
            let tab = ws.panel(panel).unwrap().active;
            ws.move_items(s.desktop.layout_items(), &[0], Some(tab), 0)?;
            s.install_test_shelf(&root, ws, false)?;
            tab
        };
        let item = app.state.borrow().bind(0);
        assert!(item.valid());
        let initial = app
            .state
            .borrow()
            .desktop
            .board
            .slot(0)
            .unwrap()
            .icon
            .middle();
        click(app.hwnd, initial, false);
        click(app.hwnd, initial, true);
        assert_eq!(app.state.borrow().browser.focus, Some(tab));
        wait(&app, tab, 2)?;
        assert_eq!(app.state.borrow().desktop.board.owner(0), Some(tab));
        assert!(app.state.borrow().desktop.board.slot(0).is_none());
        let at = {
            let s = app.state.borrow();
            let view = &s.canvas.directories[&tab];
            let p = view.frame.slots[0].icon.middle();
            Point {
                x: p.x - s.layout.bounds.left,
                y: p.y - s.layout.bounds.top,
            }
        };
        click(app.hwnd, at, false);
        assert_eq!(app.state.borrow().browser.pages[&tab].selected.len(), 1);
        send(app.hwnd, WM_LBUTTONDBLCLK, 1, at);
        assert!(
            app.state.borrow().browser.press.is_some(),
            "double click lost capture"
        );
        send(app.hwnd, WM_LBUTTONUP, 0, at);
        assert!(
            app.state.borrow().browser.pages[&tab]
                .current
                .as_ref()
                .unwrap()
                .path
                .ends_with("设计稿"),
            "did not open subfolder, {:?}",
            app.last_error.take()
        );
        wait(&app, tab, 0)?;
        for (link, n) in [(Link::Back, 2), (Link::Forward, 0), (Link::Up, 2)] {
            app.state.borrow_mut().navigate(tab, link)?;
            assert_eq!(
                app.state.borrow().browser.pages[&tab]
                    .current
                    .as_ref()
                    .unwrap()
                    .path
                    .ends_with("设计稿"),
                n == 0,
                "{link:?}"
            );
            wait(&app, tab, n)?;
        }
        app.state.borrow_mut().navigate(tab, Link::Home)?;
        assert!(app.state.borrow().desktop.board.slot(0).is_some());
        assert_eq!(fs::read(dir.join("说明.txt")).unwrap(), b"hello");
        Ok(())
    })
}

#[test]
fn mapped_views_share_reads_not_selection_and_follow_actual_files() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("mapped-files")?;
        let dir = root.join("工作资料");
        fs::create_dir_all(dir.join("项目设计")).unwrap();
        for name in [
            "记录.md",
            "报表.xlsx",
            "参考图.png",
            "构建.cmd",
            "说明.txt",
            "release.zip",
            "周一.txt",
            "周二.txt",
            "周三.txt",
            "周四.txt",
            "周五.txt",
        ] {
            fs::write(dir.join(name), [1, 2, 3]).unwrap();
        }
        let anchor = root.join("桌面.txt");
        fs::write(&anchor, b"desktop").unwrap();
        let app = Window::new(
            vec![Item {
                name: "桌面.txt".into(),
                source: anchor.clone().into(),
            }],
            false,
        )?;
        let mut tabs = Vec::new();
        {
            let mut s = app.state.borrow_mut();
            let mut ws = Workspace::default();
            let bounds = Rect {
                left: 0,
                top: 0,
                right: 1230,
                bottom: 482,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "test".into(),
                    work: bounds,
                    dpi: 120,
                }],
            })?;
            for (shape, name, x, width) in [
                (Shape::Details, "文件", 12, 580),
                (Shape::Grid, "快速访问", 610, 355),
            ] {
                let panel = ws.create(
                    shape,
                    name,
                    Placement {
                        screen: "test".into(),
                        x,
                        y: 14,
                        width,
                        height: 350,
                    },
                )?;
                let panel = ws.panel_mut(panel).unwrap();
                tabs.push(panel.active);
                panel.tabs[0].browse.root = Some(reference(&Bound::directory(&dir)?)?);
                panel.tabs[0].browse.confined = x > 500;
                panel.tabs[0].browse.read_only = x > 500;
            }
            s.install_test_shelf(&root, ws, false)?;
        }
        let (a, b) = (tabs[0], tabs[1]);
        wait(&app, a, 12)?;
        wait(&app, b, 12)?;
        {
            let s = app.state.borrow();
            assert!(Arc::ptr_eq(
                s.browser.pages[&a].data.as_ref().unwrap(),
                s.browser.pages[&b].data.as_ref().unwrap()
            ));
        }
        let table = || {
            app.state.borrow().canvas.directories[&a]
                .frame
                .details()
                .unwrap()
        };
        let date = table().columns[1].1;
        let edge = Point {
            x: date.right,
            y: date.middle().y,
        };
        let wider = Point {
            x: edge.x + 45,
            ..edge
        };
        send(app.hwnd, WM_MOUSEMOVE, 0, edge);
        send(app.hwnd, WM_LBUTTONDOWN, 1, edge);
        send(app.hwnd, WM_MOUSEMOVE, 1, wider);
        paint(&app)?;
        assert_eq!(table().columns[1].1.right, wider.x);
        app.state
            .borrow_mut()
            .canvas
            .dib
            .image()
            .save(&root.join("drag-width.png"))?;
        send(app.hwnd, WM_LBUTTONUP, 0, wider);
        paint(&app)?;
        assert_eq!(table().columns[1].1.right, wider.x);
        assert_eq!(
            app.state.borrow().canvas.directories[&b].frame.widths,
            [0; 5]
        );
        assert_eq!(app.state.borrow().canvas.directories[&a].frame.sort, None);
        let (folder, label, em) = {
            let s = app.state.borrow();
            let frame = &s.canvas.directories[&a].frame;
            let slot = &frame.slots[0];
            (
                slot.icon.middle(),
                slot.label.unwrap(),
                (frame.style.font_size * 120 + 48) / 96,
            )
        };
        click(app.hwnd, folder, false);
        rename::tests::check_row_edit(&app, &root, label, em)?;
        let text = Point {
            x: label.left + 8,
            y: label.middle().y,
        };
        menu::probe::drive(&root, "mapped-name", None, None, || {
            // Already selected via the icon: one new click on its name edits.
            click(app.hwnd, text, false);
            Ok(())
        })?;
        assert!(root.join("mapped-name.rename.png").is_file());
        let space = Point {
            x: label.right - 4,
            ..text
        };
        click(app.hwnd, space, false);
        wait(&app, a, 0)?;
        assert!(
            app.state.borrow().browser.pages[&a]
                .current
                .as_ref()
                .unwrap()
                .path
                .ends_with("项目设计")
        );
        app.state.borrow_mut().navigate(a, Link::Back)?;
        wait(&app, a, 12)?;
        let at = app.state.borrow().canvas.directories[&a].frame.slots[1]
            .icon
            .middle();
        click(app.hwnd, at, false);
        paint(&app)?;
        {
            let mut s = app.state.borrow_mut();
            assert_eq!(s.browser.pages[&a].selected.len(), 1);
            assert!(s.browser.pages[&b].selected.is_empty());
            assert_eq!(s.items().len(), 1);
            s.canvas.dib.image().save(&root.join("views.png"))?;
            s.navigate(b, Link::Up)?;
            assert_eq!(s.browser.pages[&b].current, s.browser.pages[&b].config.root);
        }
        // The attempted Up above moved keyboard focus to the second view.
        // A click must bind F2 to the first view, not its read-only peer.
        click(app.hwnd, at, false);
        assert_eq!(app.state.borrow().browser.focus, Some(a));
        {
            let s = app.state.borrow();
            let hit =
                |tab| s.directory_drop(s.canvas.directories[&tab].frame.slots[0].icon.middle());
            assert!(
                matches!(hit(a),Some(ole::Hit::Root(dest)) if Path::new(&dest.source)==dir.join("项目设计"))
            );
            assert!(matches!(hit(b), Some(ole::Hit::Reject)));
            assert!(
                matches!(s.directory_drop(at),Some(ole::Hit::Root(dest)) if Path::new(&dest.source)==dir)
            );
        }
        let zip = dir.join("release.zip");
        menu::probe::drive(&root, "file-rename", None, Some("打包.zip"), || {
            send(app.hwnd, WM_KEYDOWN, VK_F2.0 as usize, Point::default());
            Ok(())
        })?;
        assert!(!zip.exists(), "rename failed: {:?}", app.last_error.take());
        assert_eq!(fs::read(dir.join("打包.zip")).unwrap(), [1, 2, 3]);
        app.file_action(b, Action::New(crate::operations::create::Kind::Folder));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 12);
        app.file_action(a, Action::New(crate::operations::create::Kind::Folder));
        wait(&app, a, 13)?;
        wait(&app, b, 13)?;
        fs::write(dir.join("同步.txt"), b"ok").unwrap();
        wait(&app, a, 14)?;
        wait(&app, b, 14)?;
        let shell = app.shelf_context();
        app.run_shelf_command(shell, Shelf::Unmap(a), &[], POINT::default())?;
        paint(&app)?;
        assert!(!app.state.borrow().browser.pages.contains_key(&a));
        assert!(dir.join("同步.txt").is_file());
        let old = app.state.borrow().browser.pages[&b]
            .current
            .clone()
            .unwrap();
        let timeout = Instant::now() + Duration::from_secs(2);
        while let Err(e) = fs::rename(&dir, root.join("旧目录")) {
            assert!(Instant::now() < timeout, "{e}");
            std::thread::sleep(Duration::from_millis(35));
        }
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("替换.txt"), b"new").unwrap();
        assert!(verify(&old).is_err());
        app.state.borrow().browser.pages[&b]
            .feed
            .as_ref()
            .unwrap()
            .refresh();
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            app.refresh_directories();
            if app.state.borrow().browser.pages[&b].error.is_some() {
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(app.state.borrow().browser.pages[&b].data.is_none());
        assert_eq!(fs::read(anchor).unwrap(), b"desktop");
        Ok(())
    })
}

#[test]
fn large_directory_projects_visible_rows_and_discards_obsolete_sorts() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("large-view")?;
        let dir = root.join("数据");
        fs::create_dir(&dir).unwrap();
        for i in 0..2100 {
            fs::write(dir.join(format!("条目{i}.txt")), []).unwrap();
        }
        let folder = reference(&Bound::directory(&dir)?)?;
        let mut feed = source::Sources::default();
        let mut page = Page::new(&Browse {
            root: Some(folder.clone()),
            ..Default::default()
        });
        page.feed = Some(feed.get(&folder));
        let until = Instant::now() + Duration::from_secs(12);
        while page.data.is_none() {
            page.poll();
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(page.order.len(), 2100);
        page.reorder(Some(Sort::Type));
        page.reorder(Some(Sort::NameDescending));
        assert!(page.sorting.is_some());
        while page.sorting.is_some() {
            page.poll();
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(
            page.data.as_ref().unwrap().names[page.order[0]],
            "条目2099.txt"
        );
        let mut ws = Workspace::default();
        let panel = ws.create(
            Shape::Details,
            "目录",
            Placement {
                screen: "screen".into(),
                x: 0,
                y: 0,
                width: 520,
                height: 320,
            },
        )?;
        ws.panel_mut(panel).unwrap().tabs[0].browse.root = Some(folder);
        let monitor = Monitor {
            id: "screen".into(),
            work: Rect {
                left: 0,
                top: 0,
                right: 1000,
                bottom: 800,
            },
            dpi: 96,
        };
        let board = crate::model::board::Board::new(ws, &[], &[monitor], false);
        let mut images = Images::stock()?;
        let view = page.view(&board.frames()[0], None, &mut images, true);
        assert!(view.cells.len() > 1 && view.cells.len() < 24);
        assert_eq!(view.cells.len(), images.directory_rows.len());
        assert_eq!(view.frame.total, 2100);
        assert!(view.frame.scroll.is_some());
        Ok(())
    })
}

#[test]
fn selected_names_edit_and_row_space_opens_in_both_sources() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("name-hit")?;
        let dir = root.join("cellgui");
        let nested = dir.join("cellgui");
        fs::create_dir_all(&nested).unwrap();
        let app = Window::new(
            vec![Item {
                name: "cellgui".into(),
                source: dir.clone().into(),
            }],
            false,
        )?;
        let tab = {
            let mut s = app.state.borrow_mut();
            let bounds = Rect {
                left: 0,
                top: 0,
                right: 1050,
                bottom: 550,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "main".into(),
                    work: bounds,
                    dpi: 120,
                }],
            })?;
            let mut ws = Workspace::default();
            let panel = ws.create(
                Shape::Details,
                "资料",
                Placement {
                    screen: "main".into(),
                    x: 25,
                    y: 30,
                    width: 700,
                    height: 320,
                },
            )?;
            let tab = ws.panel(panel).unwrap().active;
            ws.move_items(s.desktop.layout_items(), &[0], Some(tab), 0)?;
            s.install_test_shelf(&root, ws, false)?;
            tab
        };
        paint(&app)?;
        for mapped in [false, true] {
            let frame = {
                let s = app.state.borrow();
                if mapped {
                    s.canvas.directories[&tab].frame.clone()
                } else {
                    s.desktop.board.frames()[0].clone()
                }
            };
            let slot = &frame.slots[0];
            let label = slot.label.unwrap();
            let name = Point {
                x: label.left + 10,
                y: label.middle().y,
            };
            let space = Point {
                x: label.right - 6,
                ..name
            };
            let info = Point {
                x: frame.details().unwrap().columns[4].1.middle().x,
                ..name
            };
            let blank = Point {
                y: frame.content.bottom - 12,
                ..name
            };
            let selected = || {
                let s = app.state.borrow();
                if mapped {
                    s.browser.pages[&tab].selected.len()
                } else {
                    s.desktop.selection().count()
                }
            };
            let tag = if mapped { "mapped" } else { "member" };
            // A second normal DOWN is a slow click, not the system's DBLCLK.
            click(app.hwnd, name, false);
            assert!(app.last_error.borrow().is_none());
            assert_eq!(selected(), 1);
            menu::probe::drive(&root, &format!("{tag}-slow"), None, None, || {
                click(app.hwnd, name, false);
                Ok(())
            })?;
            assert!(
                root.join(format!("{tag}-slow.rename.png")).exists(),
                "{tag} slow click: {:?}",
                app.last_error.take()
            );
            click(app.hwnd, blank, false);
            assert_eq!(selected(), 0);
            // Even an HWND double click starting off the letters cannot edit.
            click(app.hwnd, space, false);
            click(app.hwnd, name, true);
            assert!(app.last_error.borrow().is_none());
            assert_eq!(selected(), 1);
            click(app.hwnd, blank, false);
            assert_eq!(selected(), 0);
            menu::probe::drive(&root, tag, None, None, || {
                click(app.hwnd, name, false);
                click(app.hwnd, name, true);
                Ok(())
            })?;
            assert!(
                root.join(format!("{tag}.rename.png")).exists(),
                "{tag} no editor: {:?}",
                app.last_error.take()
            );
            assert_eq!(selected(), 1);
            let p = if mapped { info } else { space };
            assert!(frame.content.contains(p));
            click(app.hwnd, p, false);
            assert!(app.last_error.borrow().is_none(), "{tag} failed to open");
            let expected = if mapped { &nested } else { &dir };
            assert_eq!(
                Path::new(
                    &app.state.borrow().browser.pages[&tab]
                        .current
                        .as_ref()
                        .unwrap()
                        .path
                ),
                expected
            );
            wait(&app, tab, usize::from(!mapped))?;
        }
        assert!(nested.exists());
        Ok(())
    })
}

// Render only owned sample data. No wallpaper, real desktop or profile paths.
#[test]
#[ignore = "export the README screenshots in target/unit"]
fn readme_screenshots() -> AppResult<()> {
    use crate::{
        motion_preview::sample::{Stage, postcard},
        settings::Design,
    };
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("readme")?;
        for (design, light, file) in [
            (Design::Day, 255, "day.png"),
            (Design::Night, 0, "night.png"),
        ] {
            let mut stage = Stage::new(192, false)?;
            stage.desktop.board.set_design(design);
            let mut ws = stage.desktop.board.workspace().clone();
            for panel in &mut ws.panels {
                panel.style.reset(design);
            }
            if light == 0 {
                ws.activate(ws.panels[0].tabs[1].id)?;
            }
            stage.desktop.set_workspace(ws);
            stage.draw(false, light)?;
            stage.canvas.dib.image().save(&root.join(file))?;
        }

        let entry = root.join("设计部");
        let dir = entry.join("春季画册").join("交付文件");
        fs::create_dir_all(dir.join("印刷版")).unwrap();
        fs::create_dir_all(dir.join("源文件")).unwrap();
        for name in ["海岸.png", "峡谷.png", "山林.png", "落日.png"] {
            postcard(name).save(&dir.join(name))?;
        }
        fs::write(dir.join("交付清单.txt"), "海岸、峡谷、山林、落日").unwrap();
        let app = Window::new(
            vec![Item {
                name: "设计部".into(),
                source: entry.clone().into(),
            }],
            false,
        )?;
        let tab = {
            let mut s = app.state.borrow_mut();
            let bounds = Rect {
                left: 0,
                top: 0,
                right: 1536,
                bottom: 736,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "sample".into(),
                    work: bounds,
                    dpi: 192,
                }],
            })?;
            let mut ws = Workspace::default();
            let panel = ws.create(
                Shape::Details,
                "画册",
                Placement {
                    screen: "sample".into(),
                    x: 20,
                    y: 18,
                    width: 728,
                    height: 332,
                },
            )?;
            let tab = ws.panel(panel).unwrap().active;
            let home = ws.add_tab(panel, "参考资料")?;
            ws.move_items(s.desktop.layout_items(), &[0], Some(home), 0)?;
            ws.activate(tab)?;
            let page = &mut ws.panel_mut(panel).unwrap().tabs[0];
            page.browse.root = Some(reference(&Bound::directory(&entry)?)?);
            page.browse.confined = true;
            page.sort = Some(Sort::Name);
            s.install_test_shelf(&root, ws, false)?;
            tab
        };
        wait(&app, tab, 1)?;
        app.state
            .borrow_mut()
            .browser
            .pages
            .get_mut(&tab)
            .unwrap()
            .visit(Some(reference(&Bound::directory(&dir)?)?), None);
        wait(&app, tab, 7)?;
        let mut s = app.state.borrow_mut();
        let page = s.browser.pages.get_mut(&tab).unwrap();
        page.selected.insert(page.order[2]);
        for &i in &page.data.as_ref().unwrap().directories {
            page.sizes.insert(i, 0);
        }
        s.images = Images::stock()?;
        s.canvas = crate::render::Canvas::new(s.layout.bounds, crate::render::Background::Preview)?;
        s.project_directories();
        let State {
            canvas,
            desktop,
            images,
            ..
        } = &mut *s;
        let folder = Images::copy_sample_folder(0, 48)?.peek(0, 48).clone();
        let view = &canvas.directories[&tab];
        assert_eq!(view.frame.slots.len(), 7);
        for slot in &view.frame.slots {
            let name = &view.cells[&slot.id].frame.lines[0];
            if name.ends_with(".png") {
                images.cache_sample(slot.id, slot.image_size, &postcard(name));
            } else if !name.contains('.') {
                images.cache_sample(slot.id, slot.image_size, &folder);
            }
        }
        canvas.draw_preview(desktop, images, true, 0)?;
        canvas.dib.image().save(&root.join("folder.png"))?;
        println!("README: {}", root.display());
        Ok(())
    })
}
