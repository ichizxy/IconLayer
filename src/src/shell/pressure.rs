//! In-memory images only. No Shell provider, input desktop or user files.
mod recovery;
mod retry;

use super::*;
use crate::{
    model::{Desktop, LayoutAction, Mods, Point, Rect, Screen},
    render::{Background, Canvas, Contrast},
};
use std::collections::HashSet;

fn image(color: u32) -> Image {
    Image {
        w: 1,
        h: 1,
        data: vec![color],
    }
}

type Requests = Receiver<(u64, Request)>;
type Replies = mpsc::Sender<(u64, Reply)>;

fn cache(n: usize) -> (Images, Requests, Replies) {
    let (tx, requests) = mpsc::sync_channel(MAX_JOBS);
    let (replies, rx) = mpsc::channel();
    let images = Images {
        fallback: image(0xff90cced),
        custom: None,
        badges: true,
        directory_rows: Default::default(),
        sources: vec![Bound::item("fixture".into(), None); n],
        bin: None,
        schedule: Schedule::default(),
        ready: HashMap::new(),
        bytes: 0,
        serial: 0,
        service: None,
        tx: Some(tx),
        rx,
        generation: Arc::new(AtomicU64::new(0)),
        thumbnails: Arc::new(AtomicBool::new(true)),
        worker: None,
    };
    (images, requests, replies)
}

fn reply(key: Key) -> Reply {
    Reply::Image(Loaded {
        key,
        image: Some(image(0xffb32b68)),
        badge: Default::default(),
        kind: Kind::Icon,
    })
}

#[test]
fn recycle_bin_reloads_on_transition_and_f5_without_touching_namesakes() -> AppResult<()> {
    crate::check::menus::process::private_test(bin_transition)
}

fn bin_transition() -> AppResult<()> {
    use crate::{check, fixture, window::Window};
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_F5;

    let root = fixture::fresh_dir("bin-fix-icon")?;
    let local = root.join("回收站");
    std::fs::write(&local, b"fixture").map_err(|e| e.to_string())?;
    let items = vec![
        Item {
            source: local.into_os_string(),
            name: "回收站".into(),
        },
        Item {
            source: "::{645ff040-5081-101b-9f08-00aa002f954e}".into(),
            name: "Renamed".into(),
        },
    ];
    let window = Window::new(items, false)?;
    let (mut images, requests, replies) = cache(2);
    images.sources = (0..2).map(|id| window.state.borrow().bind(id)).collect();
    images.watch_bin(false);
    drop(std::mem::replace(
        &mut window.state.borrow_mut().images,
        images,
    ));

    let state = |occupied| {
        let (epoch, Request::BinState) = requests.try_recv().unwrap() else {
            panic!()
        };
        replies.send((epoch, Reply::BinState(occupied))).unwrap();
        window.state.borrow_mut().images.poll()
    };
    let load = |id, px, expected, color: Option<u32>| {
        let (epoch, request) = requests.try_recv().unwrap();
        let entry = Loaded {
            key: (id, px),
            image: color.map(image),
            badge: Default::default(),
            kind: Kind::Icon,
        };
        let result = match request {
            Request::Image(key, _) if id == 0 && key == entry.key => Reply::Image(entry),
            Request::BinIcon(key, full) if id == 1 && key == entry.key => {
                assert_eq!(full, expected);
                Reply::BinIcon(entry, full)
            }
            _ => panic!(),
        };
        replies.send((epoch, result)).unwrap();
        window.state.borrow_mut().images.poll()
    };
    let pixel = |id, px| window.state.borrow_mut().images.get(id, px).data[0];
    let scan = || window.state.borrow_mut().images.rescan_bin(false);
    let f5 = || check::send_owned(window.hwnd, WM_KEYDOWN, VK_F5.0 as usize, 1);

    assert!(!state(Some(false)));
    for (id, px) in [(0, 48), (1, 48), (1, 72)] {
        pixel(id, px);
        assert!(load(id, px, (id == 1).then_some(false), Some(1)));
    }
    scan();
    assert!(!state(Some(false)));
    scan();
    assert!(!state(None));
    assert_eq!(pixel(1, 48), 1);
    assert!(requests.try_recv().is_err());
    scan();
    assert!(state(Some(true)));
    assert_eq!(pixel(0, 48), 1);
    for px in [48, 72] {
        assert_eq!(pixel(1, px), 1);
        assert!(load(1, px, Some(true), Some(2)));
        assert_eq!(pixel(1, px), 2);
    }
    let generation = window.state.borrow().sync_status().0;
    f5();
    assert_eq!(window.state.borrow().sync_status().0, generation);
    assert!(state(None));
    assert_eq!(pixel(1, 48), 2);
    assert!(!load(1, 48, Some(true), None));
    assert!(window.state.borrow().images.schedule.next_retry().is_none());
    assert_eq!(pixel(1, 48), 2);
    std::fs::write(root.join("added"), b"fixture").map_err(|e| e.to_string())?;
    f5();
    assert_eq!(window.state.borrow().sync_status().0, generation + 1);
    assert!(state(Some(false)));
    assert_eq!(pixel(1, 48), 2);
    assert!(load(1, 48, Some(false), Some(3)));
    assert_eq!(pixel(1, 48), 3);
    assert_eq!(window.state.borrow().images.bytes, 12);
    assert!(requests.try_recv().is_err());
    window.check_error()
}

#[test]
fn refresh_retries_failures_and_preserves_good_pixels_until_the_latest_reply() {
    let (mut images, requests, replies) = cache(2);
    let pixels = |images: &mut Images, id| images.get(id, 48).data[0];
    let respond = |id, color: Option<u32>| {
        let (epoch, Request::Image(key, _)) = requests.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(key, (id, 48));
        replies
            .send((
                epoch,
                Reply::Image(Loaded {
                    key,
                    image: color.map(image),
                    badge: Default::default(),
                    kind: if color.is_some() {
                        Kind::Icon
                    } else {
                        Kind::Fallback
                    },
                }),
            ))
            .unwrap();
    };
    pixels(&mut images, 0);
    pixels(&mut images, 1);
    respond(0, Some(1));
    respond(1, None);
    assert!(images.poll());
    assert_eq!(images.kind(1, 48), Some(Kind::Fallback));
    images.refresh(Some(false));
    assert!(!images.thumbnails.load(Ordering::Acquire));
    assert_eq!(pixels(&mut images, 0), 1);
    images.refresh(Some(true));
    assert!(images.thumbnails.load(Ordering::Acquire));
    assert_eq!(pixels(&mut images, 0), 1);
    pixels(&mut images, 1);
    respond(0, Some(2));
    assert!(!images.poll());
    assert_eq!(pixels(&mut images, 0), 1);
    respond(0, None);
    respond(1, Some(3));
    assert!(images.poll());
    assert_eq!(pixels(&mut images, 0), 1);
    assert_eq!(pixels(&mut images, 1), 3);
    assert!(images.schedule.next_retry().is_none());
    assert!(requests.try_recv().is_err());
    assert_eq!(images.bytes, 8);
}

#[test]
fn refresh_same_catalog_via_f5_and_daily_tray() -> AppResult<()> {
    use crate::{check, live::trial::tray, window::Window};
    use windows::Win32::{Foundation::*, UI::Input::KeyboardAndMouse::VK_F5};
    check::menus::process::private_test(|| {
        let dir = crate::fixture::fresh_dir("same-catalog")?;
        let file = dir.join("item.txt");
        std::fs::write(&file, b"fixture").map_err(|e| e.to_string())?;
        let window = Window::new(
            vec![Item {
                name: "item.txt".into(),
                source: file.into_os_string(),
            }],
            false,
        )?;
        let (mut images, requests, replies) = cache(1);
        images.sources[0] = window.state.borrow().bind(0);
        let frame = || window.state.borrow().desktop.icon_frame(0);
        let original = frame();
        let px = original.image_size;
        let generation = window.state.borrow().sync_status();
        {
            let mut s = window.state.borrow_mut();
            s.images = images;
            let at = Point {
                x: (original.icon.left + original.icon.right) / 2,
                y: (original.icon.top + original.icon.bottom) / 2,
            };
            s.desktop.down(at, Mods::default());
            s.desktop.up(Point {
                x: at.x,
                y: at.y + 160,
            });
            // Simulate an obsolete system-font measurement while keeping
            // the very same saved LabelFont, source and stamps.
            s.desktop.refresh_labels(|_| {
                Ok(crate::model::MeasuredLabels {
                    labels: vec![vec!["stale".into()]],
                    line_px: 11,
                    titles: vec![],
                })
            })?;
        }
        let moved = frame().icon;
        assert_ne!(original.icon, moved);
        assert_ne!(frame().lines, original.lines);
        // Read the painted icon, not just Images::peek(). A stale retained
        // scene would otherwise pass even if the new pixels never appeared.
        let bounds = window.state.borrow().canvas.bounds;
        let target = Dib::new(bounds.right, bounds.bottom)?;
        let pixel = || {
            check::send_owned(window.hwnd, WM_PRINTCLIENT, target.dc.0 as usize, 0);
            let mut s = window.state.borrow_mut();
            let dib = &mut s.canvas.dib;
            let at = (moved.top + moved.bottom) / 2 * dib.w + (moved.left + moved.right) / 2;
            dib.pixels()[at as usize]
        };
        let respond = |color| {
            let (epoch, Request::Image(key, _)) = requests.try_recv().unwrap() else {
                panic!()
            };
            assert_eq!(key, (0, px));
            let Reply::Image(mut entry) = reply(key) else {
                unreachable!()
            };
            entry.image = Some(image(color));
            replies.send((epoch, Reply::Image(entry))).unwrap();
            assert!(window.state.borrow_mut().images.poll());
        };
        pixel();
        const RED: u32 = 0xffed4031;
        const BLUE: u32 = 0xff2455ef;
        const GREEN: u32 = 0xff228844;
        respond(RED);
        check::send_owned(window.hwnd, WM_KEYDOWN, VK_F5.0 as usize, 1);
        assert_eq!(pixel(), RED);
        respond(BLUE);
        assert_eq!(frame().lines, original.lines);
        assert_eq!(frame().icon, moved);
        assert_eq!(pixel(), BLUE);
        let tray = tray::Tray::new(window.hwnd, tray::Purpose::Daily)?;
        for msg in [WM_SETTINGCHANGE, WM_FONTCHANGE] {
            let mut forwarded = MSG::default();
            unsafe {
                SendMessageW(tray.owner(), msg, Some(WPARAM(0)), Some(LPARAM(0)));
                let notice = tray::SYSTEM_CHANGE;
                assert!(
                    PeekMessageW(&mut forwarded, Some(window.hwnd), notice, notice, PM_REMOVE)
                        .as_bool()
                );
                assert_eq!(forwarded.wParam.0, msg as usize);
                assert_eq!(forwarded.lParam.0, 0);
                DispatchMessageW(&forwarded);
            }
        }
        assert!(window.state.borrow().rescan_pending());
        std::thread::sleep(std::time::Duration::from_millis(165));
        check::send_owned(window.hwnd, WM_TIMER, 1, 0);
        assert_eq!(pixel(), BLUE);
        respond(GREEN);
        assert_eq!(pixel(), GREEN);
        assert!(requests.try_recv().is_err());
        assert_eq!(window.state.borrow().sync_status(), generation);
        assert_eq!(frame().icon, moved);
        assert!(window.state.borrow().desktop.selection().eq([0]));
        window
            .state
            .borrow_mut()
            .desktop
            .apply(LayoutAction::Undo)?;
        assert_eq!(frame().icon, original.icon);
        println!(
            "F5 + tray setting/font: stale metrics replaced, painted=red->blue->green, same listing/position/selection/undo"
        );
        window.check_error()
    })
}

#[test]
fn recycle_bin_ignores_superseded_samples_and_late_artwork() {
    let (mut images, requests, replies) = cache(1);
    let bin = Bound::item(format!("::{{{CLSID_RecycleBin:?}}}").into(), None);
    images.sources[0] = bin.clone();
    images.watch_bin(false);
    let sample = |full| {
        let (epoch, Request::BinState) = requests.try_recv().unwrap() else {
            panic!()
        };
        replies.send((epoch, Reply::BinState(Some(full)))).unwrap();
    };
    let key = (0, 74);
    let request = |images: &mut Images, expected| {
        images.get(0, 74);
        let (epoch, Request::BinIcon(k, state)) = requests.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!((k, state), (key, Some(expected)));
        epoch
    };
    let deliver = |epoch, full| {
        let Reply::Image(entry) = reply(key) else {
            unreachable!()
        };
        replies
            .send((epoch, Reply::BinIcon(entry, Some(full))))
            .unwrap();
    };

    // An in-flight read from before F5 must not satisfy the refresh.
    images.get(0, 74);
    images.rescan_bin(true);
    sample(true);
    assert!(!images.poll());
    sample(false);
    assert!(images.poll());
    let initial = request(&mut images, false);
    // Even without a namespace change, a stale size must not fill the slot.
    images.rescan_bin(false);
    sample(true);
    deliver(initial, false);
    assert!(images.poll());
    assert!(images.ready.is_empty());
    assert_eq!(request(&mut images, true), initial);
    images.replace(vec![bin], &[Some(0)]);
    images.rescan_bin(false);
    sample(true);
    images.poll();
    let current = request(&mut images, true);
    deliver(initial, true);
    assert!(!images.poll());
    assert!(images.schedule.pending().contains(&key));
    deliver(current, true);
    assert!(images.poll());
    assert_eq!(images.serial(0, 74), 1);
}

#[test]
fn mixed_dpi_drag_scales_cached_pixels_without_intermediate_requests() -> AppResult<()> {
    use crate::pixels::{fade, over};
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 960,
        bottom: 480,
    };
    let panel = |left, dpi| Screen {
        id: format!("panel-{dpi}"),
        work: Rect {
            left,
            right: left + 480,
            ..bounds
        },
        physical_dpi: dpi,
        dpi,
        line_px: (dpi / 6) as i32,
        labels: vec![vec!["item".into()]],
        checkboxes: false,
    };
    let mut desktop = Desktop::new(vec![panel(0, 144), panel(480, 96)])?;
    let mut canvas = Canvas::new(bounds, Background::Transparent)?;
    let (mut images, requests, replies) = cache(1);
    for size in [72, 48] {
        images.get(0, size);
        let (epoch, Request::Image(key, _)) = requests.try_recv().unwrap() else {
            panic!()
        };
        replies.send((epoch, reply(key))).unwrap();
    }
    assert!(images.poll());
    let expected = over(0x01000000, fade(0xffb32b68, 148));
    desktop.down(Point { x: 57, y: 38 }, Mods::default());
    let mut widths = HashSet::new();
    for x in 479..=576 {
        desktop.move_to(Point { x, y: 200 });
        canvas.draw(&desktop, &mut images, true)?;
        assert!(images.schedule.pending().is_empty());
        assert!(
            images
                .schedule
                .visible()
                .iter()
                .all(|&(_, px)| matches!(px, 48 | 72))
        );
        let row = &canvas.dib.pixels()[200 * 960..201 * 960];
        assert_eq!(row[x as usize], expected);
        widths.insert(row.iter().filter(|&&pixel| pixel == expected).count());
    }
    println!(
        "mixed DPI: {} display widths, {} cached sizes, {} extra requests",
        widths.len(),
        images.ready.len(),
        requests.try_iter().count()
    );
    assert!(widths.contains(&72) && widths.contains(&48) && widths.len() > 2);
    Ok(())
}

#[test]
fn saturated_queue_recovers_after_replacement_without_using_old_size_or_pixels() {
    let (mut images, requests, replies) = cache(MAX_JOBS + 1);
    for id in 0..=MAX_JOBS {
        images.get(id, 72);
    }
    assert_eq!(images.schedule.pending().len(), MAX_JOBS);
    images.replace(vec![Bound::item("replacement".into(), None)], &[None]);
    images.get(0, 48);
    assert!(images.schedule.queue_full() && images.schedule.pending().is_empty());
    for (epoch, request) in requests.try_iter() {
        let Request::Image(key, _) = request else {
            panic!()
        };
        replies.send((epoch, reply(key))).unwrap();
    }
    assert!(images.poll());
    assert!(images.ready.is_empty());
    images.get(0, 48);
    let (epoch, Request::Image(key, _)) = requests.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(key, (0, 48));
    replies.send((epoch, reply(key))).unwrap();
    assert!(images.poll());
    assert_eq!(images.bytes, 4);
    assert_eq!(images.kind(0, 72), None);
    assert_eq!(images.kind(0, 48), Some(Kind::Icon));
    images.reclaim();
    assert!(images.ready.is_empty() && images.bytes == 0);
}

#[test]
fn retained_pixels_match_clean_raster_and_stale_submissions_are_rejected() -> AppResult<()> {
    let bounds = Rect {
        left: -112,
        top: -39,
        right: 348,
        bottom: 411,
    };
    let mut d = Desktop::new(vec![Screen {
        id: "test".into(),
        work: bounds,
        physical_dpi: 144,
        dpi: 144,
        line_px: 24,
        labels: vec![
            vec!["甲".into(), "乙".into(), "长标签".into(), "末行".into()],
            vec!["二".into()],
            vec!["三".into()],
        ],
        checkboxes: true,
    }])?;
    let (mut images, requests, replies) = cache(3);
    let mut canvas = Canvas::new(bounds, Background::Transparent)?;
    let draw = |canvas: &mut Canvas, d: &Desktop, images: &mut Images, focus| -> AppResult<()> {
        canvas.draw(d, images, focus)?;
        canvas.check_patches(d, images, focus, &[bounds])?;
        Ok(())
    };
    draw(&mut canvas, &d, &mut images, true)?;
    d.select_item(0);
    assert!(canvas.check_patches(&d, &images, true, &[bounds]).is_err());
    draw(&mut canvas, &d, &mut images, true)?;
    draw(&mut canvas, &d, &mut images, false)?;
    for (epoch, request) in requests.try_iter() {
        let Request::Image(key, _) = request else {
            panic!()
        };
        replies.send((epoch, reply(key))).unwrap();
    }
    assert!(images.poll());
    assert!(canvas.check_patches(&d, &images, false, &[bounds]).is_err());
    draw(&mut canvas, &d, &mut images, false)?;
    canvas.cut = vec![0];
    draw(&mut canvas, &d, &mut images, true)?;
    let icon = d.icon_frame(0).icon;
    d.down(
        Point {
            x: icon.left + 30,
            y: icon.top + 30,
        },
        Mods::default(),
    );
    d.move_to(Point { x: 245, y: 272 });
    assert!(d.dragging());
    draw(&mut canvas, &d, &mut images, true)?;
    d.cancel();
    draw(&mut canvas, &d, &mut images, true)?;
    d.down(Point { x: 300, y: 299 }, Mods::default());
    for p in [
        Point { x: -90, y: -10 },
        Point { x: 30, y: 118 },
        Point { x: 300, y: 0 },
    ] {
        d.move_to(p);
        assert!(d.marquee().is_some());
        draw(&mut canvas, &d, &mut images, true)?;
    }
    d.cancel();
    canvas.cut.clear();
    canvas.contrast = Some(Contrast {
        window: 0xff000000,
        text: 0xffffffff,
        highlight: 0xffffcc00,
        active_text: 0xff000000,
    });
    draw(&mut canvas, &d, &mut images, true)?;
    d.apply(LayoutAction::Visible)?;
    draw(&mut canvas, &d, &mut images, true)?;
    d.apply(LayoutAction::Visible)?;
    draw(&mut canvas, &d, &mut images, true)
}
