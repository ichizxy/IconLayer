//! Offline filmstrip, not a screen recorder or a display FPS test.
//! From the project root: .\src\tools\Export-Motion.ps1 -Video
mod scene;

use super::*;
use crate::settings::Design;
use scene::{Input, geometry};
use std::fmt::Write as _;

#[test]
fn export() -> AppResult<()> {
    let Ok(rate) = std::env::var("ICON_LAYER_MOTION_HZ") else {
        return Ok(());
    };
    let hz: u32 = rate.parse().map_err(|_| "invalid sample rate")?;
    let dpi = std::env::var("ICON_LAYER_MOTION_DPI")
        .unwrap_or_else(|_| "144".into())
        .parse()
        .map_err(|_| "invalid sample dpi")?;
    verify!((60..=240).contains(&hz) && DPI.contains(&dpi));
    let compare = std::env::var("ICON_LAYER_MOTION_COMPARE").as_deref() == Ok("1");
    fixture::project_target()?;
    crate::check::menus::private(move || {
        let root = fixture::fresh_dir("motion")?;
        let _pin = Bound::directory(&root)?.lock_directory()?;
        let designs = if compare {
            &Design::LEGACY[..]
        } else {
            &[crate::check::motion_design()?][..]
        };
        let (start, bounds, mut images) = scene::setup(&root, dpi, designs[0])?;
        // All designs replay one input plan from the same initial workspace.
        let plan = scene::timeline(&start, compare);
        for &design in designs {
            let dir = if compare {
                let path = root.join(design.id());
                std::fs::create_dir(&path).map_err(|e| e.to_string())?;
                path
            } else {
                root.clone()
            };
            let _track = Bound::directory(&dir)?.lock_directory()?;
            let mut desktop = start.clone();
            desktop.board.set_design(design);
            desktop.sync_board();
            verify!(desktop.board.design() == design);
            println!("design={:?}", desktop.board.design());
            let mut frames = Vec::new();
            // Never include readback, PNG encoding or file I/O in CPU timings.
            play(&desktop, bounds, &mut images, hz, &plan, |_, sample, _| {
                frames.push(sample);
                Ok(())
            })?;
            play(
                &desktop,
                bounds,
                &mut images,
                hz,
                &plan,
                |n, sample, canvas| {
                    verify!(
                        frames[n].geometry == sample.geometry
                            && frames[n].painted == sample.painted
                    );
                    let path = dir.join(format!("frame-{n:04}.png"));
                    canvas.dib.image().write(new_file(&path)?)
                },
            )?;
            report(&dir, hz, dpi, &frames)?;
        }
        println!("motion_capture={}", fixture::evidence(&root));
        Ok(())
    })
}

struct Sample {
    scene: &'static str,
    at: Duration,
    update: Duration,
    draw: Duration,
    painted: bool,
    geometry: [i32; 5],
}

fn play(
    start: &Desktop,
    bounds: Rect,
    images: &mut Images,
    hz: u32,
    plan: &[(&'static str, u32, Input)],
    mut record: impl FnMut(usize, Sample, &mut Canvas) -> AppResult<()>,
) -> AppResult<()> {
    let mut desktop = start.clone();
    let mut canvas = Canvas::new(bounds, Background::Preview)?;
    canvas.draw(&desktop, images, true)?;
    let mut previous = Duration::ZERO;
    let mut n = 0;
    for &(scene, ms, input) in plan {
        for local in 0..(ms * hz).div_ceil(1000) {
            // Derive each timestamp from its index; 120 and 144 Hz do not
            // divide a second into an integer number of milliseconds.
            let at = Duration::from_secs_f64(n as f64 / hz as f64);
            let begin = Instant::now();
            let mut painted = desktop.board.tick(at - previous);
            if painted {
                desktop.sync_board();
            }
            if local == 0 {
                painted |= input.apply(&mut desktop)?;
            }
            let updated = Instant::now();
            if painted {
                canvas.draw(&desktop, images, true)?;
            }
            let draw = if painted {
                updated.elapsed()
            } else {
                Duration::ZERO
            };
            let sample = Sample {
                scene,
                at,
                update: updated - begin,
                draw,
                painted,
                geometry: geometry(&desktop),
            };
            record(n, sample, &mut canvas)?;
            previous = at;
            n += 1;
        }
        input.check(&desktop)?;
    }
    Ok(())
}

fn report(root: &Path, hz: u32, dpi: u32, frames: &[Sample]) -> AppResult<()> {
    let mut csv = String::from(
        "frame,scene,sample_hz,dpi,at_us,painted,update_us,draw_us,total_us,grid_w,grid_h,tab_left,dock_left_size,dock_right_size\n",
    );
    for (n, s) in frames.iter().enumerate() {
        let [w, h, tab, left, right] = s.geometry;
        let us = |t: Duration| t.as_secs_f64() * 1e6;
        writeln!(
            csv,
            "{n},{},{hz},{dpi},{},{},{:.1},{:.1},{:.1},{w},{h},{tab},{left},{right}",
            s.scene,
            s.at.as_micros(),
            s.painted,
            us(s.update),
            us(s.draw),
            us(s.update + s.draw),
        )
        .unwrap();
    }
    new_file(&root.join("frames.csv"))?
        .write_all(csv.as_bytes())
        .map_err(|e| e.to_string())?;

    println!(
        "Offline sampling: {hz} Hz, {dpi} dpi, {} frames. No window submission.",
        frames.len()
    );
    println!("Scene       paints / samples   update + draw (us, painted only)");
    for group in frames.chunk_by(|a, b| a.scene == b.scene) {
        let mut costs: Vec<_> = group
            .iter()
            .filter(|s| s.painted)
            .map(|s| s.update + s.draw)
            .collect();
        if costs.is_empty() {
            continue;
        }
        costs.sort_unstable();
        let percentile = |p: usize| costs[(costs.len() * p).div_ceil(100) - 1].as_micros();
        println!(
            "{:<10} {:>5} / {:<5}     p50={:>5}   p95={:>5}   max={:>5}",
            group[0].scene,
            costs.len(),
            group.len(),
            percentile(50),
            percentile(95),
            percentile(100)
        );
    }
    Ok(())
}
