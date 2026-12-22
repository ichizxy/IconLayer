//! Compare the real transparent DIB with an unobstructed drag, including
//! both labels and any pixels left behind by incremental painting.
use super::*;
use crate::{
    model::{Desktop, Mods, NativeLayout, Rect},
    screens::{Layout, Monitor},
    window::{State, Window},
};

fn point(x: i32, y: i32) -> Point {
    Point { x, y }
}

// All x coordinates in this patch are client pixels, including on a
// virtual desktop whose left monitor has a negative origin.
fn ink(app: &Window, x: i32) -> AppResult<Vec<(i32, i32, u32)>> {
    let mut state = app.state.borrow_mut();
    let State {
        desktop,
        canvas,
        images,
        ..
    } = &mut *state;
    canvas.draw(desktop, images, true)?;
    let stride = canvas.dib.w;
    let data = canvas.dib.pixels();
    let mut ink = Vec::new();
    for y in 550..800 {
        for col in 2000..3000 {
            let pixel = data[(y * stride + col) as usize];
            // The transparent layer keeps alpha 1 for hit testing.
            if pixel >> 24 > 1 {
                ink.push((col - x, y, pixel));
            }
        }
    }
    Ok(ink)
}

// Composite only our DIB, using the change of background to mark x=2560.
fn crop(app: &Window, path: &Path) -> AppResult<()> {
    let mut state = app.state.borrow_mut();
    let data = state.canvas.dib.pixels();
    let mut pixels = Vec::new();
    for y in 580..730 {
        for x in 2340..2780 {
            let bg = if x < 2560 { 0xff132235 } else { 0xff224c65 };
            pixels.push(crate::pixels::over(bg, data[y * 5120 + x]));
        }
    }
    Image {
        w: 440,
        h: 150,
        data: pixels,
    }
    .save(path)
}

pub(super) fn native_pair(app: &Window, origin: i32, grid: bool) -> AppResult<Layout> {
    let bounds = Rect {
        left: origin,
        top: 0,
        right: origin + 5120,
        bottom: 1440,
    };
    let layout = Layout {
        bounds,
        monitors: [origin, origin + 2560]
            .map(|left| Monitor {
                id: left.to_string(),
                dpi: 144,
                work: Rect {
                    left,
                    right: left + 2560,
                    bottom: 1394,
                    ..bounds
                },
            })
            .into(),
    };
    let mut s = app.state.borrow_mut();
    s.resize(layout.clone())?;
    let rows = s
        .items()
        .iter()
        .enumerate()
        .map(|(i, item)| s.bind(i).layout_item(&item.name, &item.source))
        .collect();
    let mut desktop = Desktop::listed_native(
        rows,
        NativeLayout {
            points: (0..s.items().len())
                .map(|i| Some(point(origin + 20 + i as i32 * 115, 7)))
                .collect(),
            icon: 74,
            step: point(115, 150),
            grid,
            auto: false,
        },
    )?;
    layout.reflow(s.items(), false, &mut desktop)?;
    s.desktop = desktop;
    Ok(layout)
}

#[test]
fn native_drag_pixels_cross_seam() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = fixture::fresh_dir("sync-seam")?;
        println!("Evidence: {}", fixture::evidence(&root));
        let _lease = snapshot::Bound::directory(&root)?.lock_directory()?;
        let dir = folder(&root, "primary")?;
        let public = folder(&root, "public")?;
        let names = ["a.txt", "b.txt"].map(|name| dir.join(name).into_os_string());
        for name in &names {
            fs::write(name, b"sample").map_err(io)?;
        }
        let app = Window::check_layer(&dir, &public)?;
        eventually(|| {
            let mut s = app.state.borrow_mut();
            s.images.poll();
            (0..2).all(|i| {
                s.images.get(i, 74);
                s.images.kind(i, 74).is_some()
            })
        })?;
        for i in 0..2 {
            require!(matches!(
                app.state.borrow().images.kind(i, 74),
                Some(shell::Kind::Icon | shell::Kind::Thumbnail)
            ));
        }
        let mut intact = true;
        for (origin, grid) in [(0, true), (0, false), (-2560, true)] {
            native_pair(&app, origin, grid)?;
            for count in [1, 2] {
                let start = point(2310, 640);
                let path = [2558, 2559, 2560, 2561, 2560, 2559, 2558];
                let local = |x| {
                    app.state
                        .borrow_mut()
                        .desktop
                        .move_to(point(origin + x, start.y))
                };
                {
                    let d = &mut app.state.borrow_mut().desktop;
                    d.select_item(0);
                    d.set_selected(1, count == 2);
                    d.down(point(origin + 69, 38), Mods::default());
                }
                local(start.x);
                let reference = ink(&app, start.x)?;
                require!(reference.iter().any(|&(dx, _, _)| dx > 65) == (count == 2));
                let (image, grip) = app.state.drag_image().ok_or("missing Shell drag image")?;
                require!((image.w, image.h, grip) == (74, 74, point(49, 31)));
                let lead = app
                    .state
                    .borrow()
                    .desktop
                    .frames()
                    .into_iter()
                    .find(|f| f.ghost)
                    .ok_or("missing ghost")?
                    .icon;
                require!(
                    point(lead.left + grip.x, lead.top + grip.y)
                        == point(origin + start.x, start.y)
                );
                // Review mode never enters the OLE loop.
                let mut local_ok = true;
                for x in path {
                    local(x);
                    local_ok &= ink(&app, x)? == reference;
                }
                intact &= local_ok;
                println!(
                    "origin={origin} grid={grid} count={count} grip={grip:?} local_translated={local_ok}"
                );
                app.state.feedback(None, true);
                let drag = app.controller.prepare(&names[..count], false)?;
                let target = &app.controller.0.target;
                let mut effect = drag.allowed;
                unsafe {
                    target.DragEnter(
                        &drag.data,
                        MK_LBUTTON,
                        screen(app.hwnd, start)?,
                        &mut effect,
                    )
                }
                .map_err(shell::error)?;
                assert_eq!(effect, DROPEFFECT_MOVE);
                require!(ink(&app, start.x)? == reference);
                for (step, x) in path.into_iter().enumerate() {
                    let cursor = point(x, start.y);
                    effect = drag.allowed;
                    unsafe { target.DragOver(MK_LBUTTON, screen(app.hwnd, cursor)?, &mut effect) }
                        .map_err(shell::error)?;
                    assert_eq!(effect, DROPEFFECT_MOVE);
                    assert!(app.controller.0.layout.get());
                    let pixels = ink(&app, x)?;
                    if origin == 0 && grid && matches!(step, 1 | 2) {
                        crop(&app, &root.join(format!("drag-{count}-{x}.png")))?;
                    }
                    let icons = pixels
                        .iter()
                        .filter(|&&(_, y, _)| y < start.y - grip.y + image.h)
                        .map(|&(dx, _, _)| x + dx);
                    let left = icons.clone().min().ok_or("missing drag pixels")?;
                    let right = icons.filter(|&col| col < left + 74).max().unwrap();
                    println!(
                        "origin={origin} grid={grid} count={count} client={x} leading_ink={left}..{right} all_ink={} translated={}",
                        pixels.len(),
                        pixels == reference
                    );
                    intact &= left < 2560 && right >= 2560 && pixels == reference;
                }
                unsafe { target.DragLeave() }.map_err(shell::error)?;
                require!(ink(&app, start.x)?.is_empty());
                drop(drag);
                app.state.borrow_mut().desktop.cancel();
            }
        }
        require!(intact);
        app.check_error()
    })
}
