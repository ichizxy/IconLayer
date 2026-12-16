//! Measure-Glass.ps1: identical Dock sweeps with and without a 30 Hz texture.
//! Private layered HWND only. The synthetic mailbox skips discovery, capture
//! and area reduction but uses the real filter, damage, paint and upload path.
use super::super::measure::pump;
use super::*;
use crate::wallpaper::{Feed, READY, tests::synthetic};
use std::{rc::Rc, sync::mpsc, thread};

#[test]
#[ignore = "Run with tools/Measure-Glass.ps1 on a private non-input desktop"]
fn dock_sweep() -> AppResult<()> {
    let adaptive = match std::env::var("ICON_LAYER_GLASS_LAYOUT").as_deref() {
        Ok("adaptive") => true,
        Ok("reference") => false,
        _ => return Err("Use tools/Measure-Glass.ps1 to choose a layout".into()),
    };
    fixture::project_target()?;
    process::private_test(|| exercise(adaptive, Study::Glass))
}

fn texture(width: usize, height: usize, n: u32) -> Vec<u32> {
    let mut v = Vec::with_capacity(width * height);
    for y in 0..height as u32 {
        for x in 0..width as u32 {
            let r = ((x * 3 + y * 2 + n * 23) % 512).abs_diff(256).min(255);
            v.push(0xff000000 | (r << 16) | ((48 + r / 2) << 8) | (255 - r));
        }
    }
    v
}

pub(super) fn compare(p: &Probe, dock: PanelId, grid: PanelId) -> AppResult<()> {
    let area = p.window.state.borrow().canvas.bounds;
    verify!(p.window.state.borrow().canvas.wallpaper_bounds() == Some(area));
    let width = (area.right - area.left) as usize;
    let height = (area.bottom - area.top) as usize;

    // Sample the same bottom corner of the untouched grid in both trials.
    // The DIB starts at the virtual origin, which may be negative.
    let grid = panel(p, grid);
    let inset = (35 * grid.dpi as i32 + 72) / 144;
    let point = Point {
        x: grid.bounds.right - inset,
        y: grid.bounds.bottom - inset,
    };
    verify!(area.contains(point) && grid.bounds.contains(point));
    let index = (point.y - area.top) as usize * width + (point.x - area.left) as usize;
    trial(p, dock, index, None, None)?;

    let (feed, send) = synthetic(p.window.hwnd, area);
    let feed = Rc::new(feed);
    let (stop, done) = mpsc::channel::<()>();
    // Dropping the sender at settle (or on an early error) ends the producer.
    // Join it before releasing the mailbox or destroying its target HWND.
    thread::scope(|scope| {
        scope.spawn(move || {
            let (w, h) = (width / 8, height / 8);
            let begin = Instant::now();
            let mut n = 0;
            while done.try_recv() == Err(mpsc::TryRecvError::Empty) {
                send(w, h, texture(w, h, n));
                n = (n + 1).max((begin.elapsed().as_secs_f64() * 30.).ceil() as u32);
                thread::sleep(
                    (begin + Duration::from_secs_f64(n as f64 / 30.))
                        .saturating_duration_since(Instant::now()),
                );
            }
        });
        trial(p, dock, index, Some(&feed), Some(stop))
    })
}

fn trial(
    p: &Probe,
    dock: PanelId,
    index: usize,
    feed: Option<&Rc<Feed>>,
    mut stop: Option<mpsc::Sender<()>>,
) -> AppResult<()> {
    let colour = || p.window.state.borrow_mut().canvas.dib.pixels()[index];
    let mut glass = colour();
    let base = glass;
    let name = if feed.is_some() { "motion" } else { "none" };
    let rest = panel(p, dock);
    verify!(rest.slots.len() == 10);
    let natural = widths(p, dock);
    let mut previous = natural.clone();
    let mut last = frame()?.id;
    let origin = Instant::now();
    let mut csv = String::from(
        "phase,t_us,frame,draw_us,ulw_us,total_us,moved,bg_paint,bg_pixel,step,send_us,colour,w0,w1,w2,w3,w4,w5,w6,w7,w8,w9\n",
    );
    let mut active_ticks = 0;
    let mut fallback_ticks = 0;
    let mut changes = 0;
    let mut ready = 0;
    let mut movement = 0;
    let mut scripted = 0;
    let mut inputs = 0;
    let mut idle_ticks = 0;
    let mut idle_uploads = 0;
    let mut idle_us = 0;
    let mut gpu_patches = 0;
    let mut sent = origin;
    for (phase, length) in [
        ("warm", 600),
        ("active", 3200),
        ("settle", 700),
        ("idle", 1100),
    ] {
        let start = Instant::now();
        let gpu_start = crate::render::GPU_PATCHES.get();
        let until = start + Duration::from_millis(length);
        let mut step = 0;
        if phase == "settle" {
            drop(stop.take());
            p.send(WM_MOUSELEAVE, 0, 0);
        }
        let sweep = matches!(phase, "warm" | "active");
        while Instant::now() < until {
            let due = start + Duration::from_millis(step * 80);
            if sweep && Instant::now() >= due {
                let pos = [1, 2, 3, 4, 5, 6, 7, 8, 7, 6, 5, 4, 3, 2][scripted % 14];
                sent = Instant::now();
                move_pointer(p, center(rest.slots[pos].icon));
                scripted += 1;
                step += 1;
                if phase == "active" {
                    inputs += 1;
                }
            }
            let deadline = if sweep {
                until.min(start + Duration::from_millis(step * 80))
            } else {
                until
            };
            // READY may defer. A resume *after* EndPaint belongs to the
            // next upload, never release that frame's backpressure here.
            let mut painting = false;
            pump(p, deadline, |msg| {
                if msg.hwnd == p.window.hwnd {
                    if msg.message == READY {
                        p.window
                            .receive_test_wallpaper(feed.expect("unexpected source"));
                        if phase == "active" {
                            ready += 1;
                        }
                    }
                    if msg.message == WM_PAINT {
                        painting = feed.is_some_and(|f| f.test_painting());
                    }
                    if matches!(msg.message, WM_TIMER | crate::window::SHELF_WAKE)
                        && msg.wParam.0 == FRAME_TIMER
                    {
                        if phase == "active" {
                            active_ticks += 1;
                            fallback_ticks += usize::from(msg.message == WM_TIMER);
                        }
                        if phase == "idle" {
                            idle_ticks += 1;
                        }
                    }
                }
                false
            })?;
            if painting {
                feed.unwrap().painted();
            }
            let f = frame()?;
            if f.id == last {
                continue;
            }
            verify!(f.id == last + 1);
            last = f.id;
            let current = widths(p, dock);
            let moved = current != previous;
            previous = current;
            let pixel = colour();
            if phase == "active" {
                movement += usize::from(moved);
                changes += usize::from(pixel != glass);
            }
            if phase == "idle" {
                idle_uploads += 1;
            }
            write!(
                csv,
                "{phase},{},{},{},{},{},{},{},{},{},{},{pixel:08x}",
                us(f.at - origin),
                f.id,
                us(f.submit - f.draw),
                us(f.at - f.submit),
                us(f.at - f.draw),
                u8::from(moved),
                u8::from(painting),
                u8::from(pixel != glass),
                step,
                us(sent - origin)
            )
            .unwrap();
            for width in &previous {
                write!(csv, ",{width}").unwrap();
            }
            csv.push('\n');
            glass = pixel;
        }
        if phase == "active" {
            gpu_patches = crate::render::GPU_PATCHES.get() - gpu_start;
        }
        if phase == "idle" {
            idle_us = us(start.elapsed());
        }
    }
    fs::write(p.dir.join(format!("{name}.csv")), csv).map_err(|e| e.to_string())?;
    println!(
        "case={name} inputs={inputs} ticks={active_ticks} fallback={fallback_ticks} moved={movement} ready={ready} pixels={changes} gpu_patches={gpu_patches} idle_us={idle_us} idle_ticks={idle_ticks} idle_uploads={idle_uploads}"
    );
    verify!(
        inputs == 40
            && movement > 40
            && active_ticks > 40
            && !p.window.state.borrow().desktop.board.animating()
    );
    verify!(if feed.is_some() {
        ready > 60 && changes > 50
    } else {
        ready == 0 && changes == 0
    });
    verify!(previous == natural && glass == base && idle_ticks == 0 && idle_uploads == 0);
    p.window.check_error()
}
