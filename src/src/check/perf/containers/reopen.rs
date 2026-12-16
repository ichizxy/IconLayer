//! cargo test --manifest-path src/Cargo.toml --target-dir target --release --offline --locked -p icon-layer check::perf::containers::reopen::rapid_toggle -- --ignored --exact --nocapture --test-threads=1
use super::*;

#[test]
#[ignore = "Measure repeated reversals on a private non-input desktop"]
fn rapid_toggle() -> AppResult<()> {
    fixture::project_target()?;
    process::private_test(|| exercise(true, Study::Reopen))
}

fn report(name: &str, mut values: Vec<u64>) {
    values.sort_unstable();
    let n = values.len();
    if n > 0 {
        let q = |p: usize| values[(n * p).div_ceil(100) - 1];
        println!("{name} n={n} p50={} p95={} max={}", q(50), q(95), q(100));
    }
}

pub(super) fn repeat(p: &Probe, trace: &mut Trace, id: PanelId) -> AppResult<()> {
    let mut poses = String::from("frame,closed,bottom_px,press_model_px,press_submitted_px\n");
    println!("display_hz={}", screens::animation_hz(p.window.hwnd));
    burst(p, trace, id, &mut poses, "rapid", 60)?;
    burst(p, trace, id, &mut poses, "faster", 35)?;
    fs::write(p.dir.join("frames.csv"), &trace.rows).map_err(|e| e.to_string())?;
    fs::write(p.dir.join("poses.csv"), poses).map_err(|e| e.to_string())?;
    p.window.check_error()
}

fn burst(
    p: &Probe,
    trace: &mut Trace,
    id: PanelId,
    poses: &mut String,
    scene: &str,
    interval: u64,
) -> AppResult<()> {
    const COUNT: usize = 24;
    println!("scene={scene} interval_ms={interval} releases={COUNT}");
    let mut posts = Vec::new();
    let mut gaps = Vec::new();
    let mut stages = Vec::new();
    let mut first = [Vec::new(), Vec::new()];
    let mut reverse = [Vec::new(), Vec::new()];
    let mut steps = Vec::new();
    let mut previous: Option<(Instant, i32)> = None;
    let mut last_id = frame()?.id;
    for run in 0..COUNT {
        let before = panel(p, id);
        // A timer can have advanced the model just before DOWN without a
        // WM_PAINT yet. Include that outstanding step in the screen result
        // but distinguish it from momentum introduced by the new spring.
        let model = before.bounds.bottom;
        let submitted = previous.map_or(model, |(_, bottom)| bottom);
        let point = center(before.fold.unwrap());
        p.mouse(WM_LBUTTONDOWN, point, 1);
        let start = Instant::now();
        let e = trace.input(p, scene, run, WM_LBUTTONUP, point, 0)?;
        posts.push(e.us[0]);
        verify!(panel(p, id).collapsed != before.collapsed);
        // Distinguish a quick takeover repaint from actual movement toward
        // the new target. Track the rendered bottom edge of this top-anchored
        // grid instead of the logical collapsed flag that changes on release.
        let mut progress = [None; 2];
        let mut wrong_way = [0; 2];
        let mut sample = |f: Frame| {
            assert_eq!(f.id, last_id + 1, "missing submission");
            last_id = f.id;
            let s = p.window.state.borrow();
            let grid = s
                .desktop
                .board
                .frames()
                .iter()
                .find(|g| g.id == id)
                .unwrap();
            let bottom = grid.bounds.bottom;
            writeln!(
                poses,
                "{},{},{bottom},{model},{submitted}",
                f.id, grid.paint.closed
            )
            .unwrap();
            for (i, origin) in [model, submitted].into_iter().enumerate() {
                let delta = bottom - origin;
                let toward = if before.collapsed { delta } else { -delta };
                if toward > 0 && progress[i].is_none() {
                    progress[i] = Some(us(f.at - start));
                }
                wrong_way[i] = wrong_way[i].max(-toward);
            }
            if let Some((last, y)) = previous.replace((f.at, bottom)) {
                gaps.push(us(f.at - last));
                steps.push(u64::from(bottom.abs_diff(y)));
            }
            stages.push(us(f.at - f.draw));
        };
        sample(e.frame);
        let ms = if run + 1 == COUNT { 350 } else { interval };
        trace.observe_until(p, scene, run, start + Duration::from_millis(ms), sample)?;
        for i in 0..2 {
            first[i].extend(progress[i]);
            reverse[i].push(wrong_way[i] as u64);
        }
    }
    let end = panel(p, id);
    verify!(first.iter().all(|v| !v.is_empty()));
    verify!(!end.collapsed && end.paint.closed == 0 && end.slots.len() == 12);
    verify!(!p.window.state.borrow().desktop.board.animating());
    let initial = frame()?.id;
    let ticks = trace.observe(p, "idle", 0, 1000)?;
    let idle = frame()?.id - initial;
    println!("idle_ms=1000 animation_ticks={ticks} submitted={idle}");
    report("post_to_ulw_us", posts);
    report("submit_gap_us", gaps);
    report("draw_ulw_us", stages);
    let [model, submitted] = first;
    report("first_progress_model_us", model);
    report("first_progress_submitted_us", submitted);
    let [model, submitted] = reverse;
    report("wrong_way_model_px", model);
    report("wrong_way_submitted_px", submitted);
    report("step_px", steps);
    verify!(ticks == 0 && idle == 0);
    Ok(())
}
