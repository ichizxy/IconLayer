//! Exercise both observers on the same real, privately mounted HWND. Only
//! the reported display/session samples and monotonic clock are synthetic.
use super::*;
use crate::{
    model::Rect,
    ole::Host as _,
    screens::{Layout, Monitor},
    window::Window,
};
use display::{Frame, Transition};
use std::time::{Duration, Instant};

#[test]
fn mounted_work_area_expansion() -> AppResult<()> {
    crate::check::menus::process::private_test(|| probe::trial_host(expansion))
}

fn width(hwnd: HWND, w: i32, r: Rect) -> AppResult<()> {
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            w,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE,
        )
    }
    .map_err(error)
}

fn expansion() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let scope = Scope::Mounted(id());
    let host = Host::find(scope)?;
    let dir = crate::fixture::fresh_dir("sync-display-change")?;
    let (a, b) = (dir.join("a"), dir.join("b"));
    for path in [&a, &b] {
        std::fs::create_dir(path).map_err(|e| e.to_string())?;
    }
    for i in 0..3 {
        std::fs::write(a.join(format!("{i}.txt")), b"display").map_err(|e| e.to_string())?;
    }
    let app = Window::check_layer(&a, &b)?;
    let layer = app.hwnd;
    assert!(host.confirmed());
    mount(host, layer)?;
    tag(layer, scope)?;
    app.prepare_mounted_frame(host.view)?;
    let lease = Binding {
        host,
        layer,
        owner: id(),
    };
    assert!(lease.intact() && host.clean());
    tag(host.native, scope)?;
    lease.arm()?;
    unsafe {
        let _ = ShowWindow(host.native, SW_HIDE);
    }
    reveal(layer)?;
    let current = Layout::physical()?;
    let r = current.bounds;
    let w = r.right - r.left;
    let old = Rect {
        right: r.left + w / 2,
        ..r
    };
    width(layer, w / 2, r)?;
    assert!(host.available() && lease.armed() && lease.managed_layer());
    assert!(!lease.intact());
    let previous = Layout {
        bounds: old,
        monitors: current.monitors.clone(),
    };
    let mut coverage = guard::Coverage::new(scope, Some(previous.clone()));
    let now = Instant::now();
    let stalled = Transition::default();
    let geometry = || Some(current.clone());
    let later = |ms| now + Duration::from_millis(ms);
    assert!(!coverage.check(lease, false, Some(current.clone()), now)); // startup or trial
    assert!(!coverage.check(lease, true, Some(previous.clone()), now)); // an unrelated clip
    assert!(
        stalled
            .observe(lease, &current, geometry(), false, now)
            .is_err()
    );
    assert!(coverage.check(lease, true, geometry(), now));
    assert!(matches!(
        stalled.observe(lease, &previous, geometry(), false, now)?,
        Frame::Submit(_)
    ));
    // A subsequent incomplete reading must not reset either timeout.
    assert!(coverage.check(lease, true, None, later(600)));
    assert!(matches!(
        stalled.observe(lease, &previous, None, false, later(600))?,
        Frame::Wait
    ));
    unsafe {
        let _ = ShowWindow(host.native, SW_SHOWNOACTIVATE);
    }
    assert!(!coverage.check(lease, true, geometry(), later(700)));
    assert!(
        stalled
            .observe(lease, &previous, geometry(), false, later(700))
            .is_err()
    );
    unsafe {
        let _ = ShowWindow(host.native, SW_HIDE);
    }
    assert!(lease.present());
    assert!(!coverage.check(lease, true, geometry(), later(800)));
    assert!(
        stalled
            .observe(lease, &previous, geometry(), false, later(800))
            .is_err()
    );
    println!(
        "unrelated_clip=denied startup_or_trial=denied stalled_at_800ms=denied native_visible=denied before_confirmation=blocked"
    );
    let mut large = current.clone();
    large.bounds.right += 128;
    let mut dpi = current.clone();
    dpi.monitors[0].dpi += 48;
    for (case, before, delayed) in [
        ("grow", previous, host.view),
        ("shrink", large, host.root),
        ("dpi_only", dpi, host.native),
    ] {
        let transition = Transition::default();
        let mut guard = guard::Coverage::new(scope, Some(before.clone()));
        width(layer, before.bounds.right - before.bounds.left, r)?;
        app.state.borrow_mut().resize(before.clone())?;
        width(delayed, w / 2, r)?;
        assert!(lease.present() && !lease.intact());
        assert!(guard.check(lease, true, geometry(), now));
        assert!(matches!(
            transition.observe(lease, &before, geometry(), false, now)?,
            Frame::Wait
        ));
        assert!(!app.submit_display(None)?);
        assert!(transition.pending() && !app.state.available() && !app.state.can_commit());

        width(delayed, w, r)?;
        let Frame::Submit(next) =
            transition.observe(lease, &before, geometry(), false, later(250))?
        else {
            panic!("expected a full frame for {case}");
        };
        assert!(app.submit_display(Some(next))?);
        assert!(lease.intact() && lease.aligned(&current));
        // A bad read just after upload must not unlock input. Even though
        // the model now matches the next read, a full retry is required.
        assert!(matches!(
            transition.observe(lease, &current, None, true, later(260))?,
            Frame::Wait
        ));
        assert!(guard.check(lease, true, None, later(400)));
        assert!(transition.pending() && !app.state.can_commit());
        let Frame::Submit(retry) =
            transition.observe(lease, &current, geometry(), false, later(500))?
        else {
            panic!("same layout did not retry for {case}");
        };
        assert!(app.submit_display(Some(retry))?);
        assert!(matches!(
            transition.observe(lease, &current, geometry(), true, later(510))?,
            Frame::Current
        ));
        assert!(!transition.pending() && lease.intact() && lease.aligned(&current));
        assert!(guard.check(lease, true, geometry(), later(600)));
        println!("{case}: host_lag=wait incomplete_snapshot=retry full_frame=confirmed");
    }
    consecutive_changes(lease, &app, &current)?;
    session_changes(lease, &app, &current)?;
    dock_and_resume(lease, &app, &current)?;
    dense_free_positions(lease, &app, r)?;
    unsafe {
        let _ = ShowWindow(layer, SW_HIDE);
        let _ = ShowWindow(host.native, SW_SHOWNOACTIVATE);
    }
    lease.retire();
    assert!(lease.finished());
    println!("resubmitted=true full_coverage=true restored=true");
    Ok(())
}

fn dock_and_resume(lease: Binding, app: &Window, current: &Layout) -> AppResult<()> {
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let r = current.bounds;
    let w = r.right - r.left;
    let mut docked = current.clone();
    docked.bounds.left -= w;
    docked.monitors.push(Monitor {
        id: "dock".into(),
        work: Rect {
            left: r.left - w,
            right: r.left,
            ..r
        },
        dpi: 144,
    });
    let mut moved = docked.clone();
    moved.bounds.left = r.left;
    moved.bounds.right += w;
    moved.monitors.last_mut().unwrap().work = Rect {
        left: r.right,
        right: r.right + w,
        ..r
    };
    for (case, from, to) in [
        ("attach", current, &docked),
        ("move", &docked, &moved),
        ("detach", &moved, current),
        ("wake", current, current),
    ] {
        let owner = Transition::default();
        let mut guard = guard::Coverage::new(lease.host.scope, Some(from.clone()));
        width(lease.host.view, w / 2, r)?;
        let sleep = |guard: &guard::Coverage, ms, elapsed| {
            owner.budget.observe_sleep(at(ms), elapsed);
            guard.budget.observe_sleep(at(ms), elapsed);
        };
        sleep(&guard, 0, 1000);
        assert!(guard.check(lease, true, None, now));
        assert!(matches!(
            owner.observe(lease, from, None, false, now)?,
            Frame::Wait
        ));
        let base = if case == "wake" {
            // Sleep in the middle of a failed read, then wake on the same display.
            sleep(&guard, 60_000, 60_800);
            60_000
        } else {
            0
        };
        for ms in [base + 200, base + 1500] {
            assert!(guard.check(lease, true, Some(to.clone()), at(ms)));
            assert!(matches!(
                owner.observe(lease, from, Some(to.clone()), false, at(ms))?,
                Frame::Wait
            ));
        }
        // The dock may bounce back to the actual physical mode. Submit only
        // that mode on the private HWND; no real monitor is ever changed.
        width(lease.host.view, w, r)?;
        if to != current {
            assert!(matches!(
                owner.observe(lease, from, Some(current.clone()), false, at(base + 1600))?,
                Frame::Wait
            ));
        }
        let Frame::Submit(frame) =
            owner.observe(lease, from, Some(current.clone()), false, at(base + 1900))?
        else {
            panic!("{case}: final layout was not submitted");
        };
        assert_eq!(&frame, current);
        assert!(app.submit_display(Some(frame))?);
        assert!(matches!(
            owner.observe(lease, current, Some(current.clone()), true, at(base + 1910))?,
            Frame::Current
        ));
        assert!(guard.check(lease, true, Some(current.clone()), at(base + 2000)));
        println!(
            "owner+guard: {case} partial_sample=held lag_at_1500ms=admitted final_frame=confirmed"
        );
    }
    Ok(())
}

fn session_changes(lease: Binding, app: &Window, current: &Layout) -> AppResult<()> {
    let r = current.bounds;
    let w = r.right - r.left;
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let sample = || Some(current.clone());
    let mut before = current.clone();
    before.bounds.right += 128;
    app.state.borrow_mut().resize(before.clone())?;
    width(lease.layer, w + 128, r)?;
    let owner = Transition::default();
    let mut guard = guard::Coverage::new(lease.host.scope, Some(before.clone()));
    let edge = |guard: &guard::Coverage, ms| {
        owner.budget.handoff(at(ms));
        guard.budget.handoff(at(ms));
    };

    // The shell clips first, while enumeration still reports the old mode.
    edge(&guard, 0);
    width(lease.host.view, w / 2, r)?;
    for ms in [0, 250, 1000] {
        assert!(guard.check(lease, true, Some(before.clone()), at(ms)));
        assert!(matches!(
            owner.observe(lease, &before, Some(before.clone()), false, at(ms))?,
            Frame::Wait
        ));
        assert!(!app.submit_display(None)?);
        assert!(owner.pending() && !app.state.available() && !app.state.can_commit());
    }
    // A valid intermediate mode and two broadcasts cannot trigger reflow.
    width(lease.host.view, w, r)?;
    let mut temp = current.clone();
    temp.monitors[0].dpi += 48;
    for ms in [1100, 1101] {
        assert!(matches!(
            owner.observe(lease, &before, Some(temp.clone()), false, at(ms))?,
            Frame::Wait
        ));
    }
    assert!(matches!(
        owner.observe(lease, &before, None, false, at(1200))?,
        Frame::Wait
    ));
    assert!(matches!(
        owner.observe(lease, &before, sample(), false, at(1300))?,
        Frame::Wait
    ));
    assert!(lease.aligned(&before) && !lease.aligned(current));
    let Frame::Submit(frame) = owner.observe(lease, &before, sample(), false, at(1550))? else {
        panic!("stable RDP mode did not submit");
    };
    assert!(app.submit_display(Some(frame))?);
    assert!(matches!(
        owner.observe(lease, current, sample(), true, at(1560))?,
        Frame::Current
    ));
    assert!(!owner.pending() && guard.check(lease, true, sample(), at(1600)));
    assert!(lease.intact() && lease.aligned(current));
    println!(
        "rdp: coverage_first=wait transient_mode=held input=blocked full_frame_at_1560ms=confirmed"
    );

    // Returning to the console: both processes see geometry before WTS.
    // Further changes cannot buy time for a continuously clipped host.
    let mut guard = guard::Coverage::new(lease.host.scope, Some(before.clone()));
    width(lease.host.view, w / 2, r)?;
    for ms in [6000, 6600, 7000, 10999] {
        if ms == 6600 || ms == 10999 {
            edge(&guard, ms);
        }
        assert!(guard.check(lease, true, sample(), at(ms)));
        assert!(matches!(
            owner.observe(lease, &before, sample(), false, at(ms))?,
            Frame::Wait
        ));
    }
    // Even an active handoff cannot excuse a broken visibility contract.
    unsafe {
        let _ = ShowWindow(lease.host.native, SW_SHOWNOACTIVATE);
    }
    assert!(!guard.check(lease, true, sample(), at(10999)));
    assert!(
        owner
            .observe(lease, &before, sample(), false, at(10999))
            .is_err()
    );
    unsafe {
        let _ = ShowWindow(lease.host.native, SW_HIDE);
    }
    assert!(lease.present() && !lease.intact());
    assert!(!guard.check(lease, true, sample(), at(11000)));
    assert!(
        owner
            .observe(lease, &before, sample(), false, at(11000))
            .is_err()
    );
    width(lease.host.view, w, r)?;
    println!(
        "owner+guard: geometry_first=upgraded_at_600ms native_visible=denied repeated_edge_at_4999ms=bounded stalled_at_5000ms=denied"
    );
    Ok(())
}

fn consecutive_changes(lease: Binding, app: &Window, current: &Layout) -> AppResult<()> {
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut before = current.clone();
    before.monitors[0].dpi += 48;
    let owner = Transition::default();
    let mut guard = guard::Coverage::new(lease.host.scope, Some(before.clone()));
    let sample = || Some(current.clone());
    assert!(guard.check(lease, true, sample(), now));
    let Frame::Submit(frame) = owner.observe(lease, &before, sample(), false, now)? else {
        panic!("first change was not submitted");
    };
    assert!(app.submit_display(Some(frame))?);
    for ms in [200, 400, 600] {
        assert!(guard.check(lease, true, sample(), at(ms)));
        assert!(matches!(
            owner.observe(lease, current, sample(), ms == 200, at(ms))?,
            Frame::Current
        ));
    }
    // The old deadline has just expired. Both observers see the same new
    // expansion, while the HWND remains at the confirmed first width.
    let mut growing = current.clone();
    for ms in [810, 1080, 1550, 1610] {
        growing.bounds.right += 100;
        let allowed = ms < 1610;
        assert_eq!(
            guard.check(lease, true, Some(growing.clone()), at(ms)),
            allowed
        );
        let proposal = owner.observe(lease, current, Some(growing.clone()), false, at(ms));
        if allowed {
            assert!(matches!(proposal?, Frame::Submit(_)));
        } else {
            assert!(proposal.is_err());
        }
    }
    println!("owner+guard: second_change_at_810ms=admitted uninterrupted_lag_at_1610ms=denied");
    Ok(())
}

fn repeat_handoff(
    lease: Binding,
    app: &Window,
    stable: &Layout,
    temporary: &Layout,
) -> AppResult<()> {
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let owner = Transition::default();
    let mut guard = guard::Coverage::new(lease.host.scope, Some(stable.clone()));
    let frame =
        |layout: &Layout, ms| owner.observe(lease, stable, Some(layout.clone()), false, at(ms));
    let r = stable.bounds;
    let w = r.right - r.left;

    // The clip comes before the first changed layout. The transient ID
    // fits neither the native free positions nor the durable profile.
    owner.budget.handoff(now);
    guard.budget.handoff(now);
    width(lease.host.view, w / 2, r)?;
    assert!(guard.check(lease, true, Some(stable.clone()), now));
    assert!(matches!(frame(stable, 0)?, Frame::Wait));
    width(lease.host.view, w, r)?;
    for ms in [50, 300] {
        assert!(matches!(frame(temporary, ms)?, Frame::Wait));
    }
    assert!(matches!(frame(stable, 400)?, Frame::Wait));
    let Frame::Submit(recovered) = frame(stable, 650)? else {
        panic!("durable mode was not resubmitted");
    };
    assert_eq!(&recovered, stable);
    assert!(app.submit_display(Some(recovered))?);
    assert!(matches!(
        owner.observe(lease, stable, Some(stable.clone()), true, at(660))?,
        Frame::Current
    ));
    assert!(guard.check(lease, true, Some(stable.clone()), at(660)));

    // A new loss starts while the previous edge is still recent. WTS
    // catches up after that edge expires. Only the new loss sets its cap.
    let mut next = stable.clone();
    next.bounds.right += 128;
    width(lease.host.view, w / 2, r)?;
    for ms in [4800, 5100, 5600, 9799] {
        if ms == 5100 || ms == 9799 {
            owner.budget.handoff(at(ms));
            guard.budget.handoff(at(ms));
        }
        assert!(guard.check(lease, true, Some(next.clone()), at(ms)));
        assert!(matches!(frame(&next, ms)?, Frame::Wait));
    }
    assert!(!guard.check(lease, true, Some(next.clone()), at(9800)));
    assert!(frame(&next, 9800).is_err());
    width(lease.host.view, w, r)?;
    println!(
        "owner+guard: clip_first transient_id_at_300ms=held durable_at_400ms=preserved second_loss=4800ms late_edge=5100ms at_5600ms=admitted at_9800ms=denied"
    );
    Ok(())
}

fn dense_free_positions(lease: Binding, app: &Window, bounds: Rect) -> AppResult<()> {
    use crate::{
        failure::HostError,
        model::{Desktop, NativeLayout, Point},
    };
    let stable = Layout {
        bounds,
        monitors: vec![Monitor {
            id: "persistent".into(),
            work: Rect {
                left: 0,
                top: 0,
                right: 230,
                bottom: 205,
            },
            dpi: 144,
        }],
    };
    let mut temporary = stable.clone();
    temporary.monitors[0].id = "transient:DISPLAY1".into();
    let rows = app.state.borrow().desktop.layout_items().to_vec();
    let mut native = Desktop::listed_native(
        rows,
        NativeLayout {
            points: [0, 77, 154].map(|x| Some(Point { x, y: 7 })).into(),
            icon: 74,
            step: Point { x: 115, y: 150 },
            grid: false,
            auto: false,
        },
    )?;
    stable.reflow(app.state.borrow().items(), true, &mut native)?;
    assert_eq!(native.grid_centers().count(), 2);
    app.state.borrow_mut().desktop = native;
    assert!(app.submit_display(Some(stable.clone()))?);
    let positions = || [0, 1, 2].map(|id| app.state.borrow().desktop.icon_frame(id).icon);
    let original = positions();
    repeat_handoff(lease, app, &stable, &temporary)?;
    assert_eq!(positions(), original);
    let owner = Transition::default();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let sample =
        |layout: &Layout, ms| owner.observe(lease, &stable, Some(layout.clone()), false, at(ms));
    for ms in [0, 250] {
        assert!(matches!(sample(&temporary, ms)?, Frame::Wait));
        assert!(!app.submit_display(None)?);
    }
    let Frame::Submit(recovered) = sample(&stable, 500)? else {
        panic!("durable monitor did not recover");
    };
    assert!(app.submit_display(Some(recovered))?);
    assert!(matches!(
        owner.observe(lease, &stable, Some(stable.clone()), true, at(510))?,
        Frame::Current
    ));
    assert_eq!(positions(), original);

    // A permanently unavailable interface must eventually use the actual
    // fallback identity, and genuine exhaustion must retain its category.
    assert!(matches!(sample(&temporary, 1000)?, Frame::Wait));
    let Frame::Submit(fallback) = sample(&temporary, 1500)? else {
        panic!("permanent path loss was never projected");
    };
    assert!(matches!(
        app.submit_display(Some(fallback)),
        Err(HostError::Capacity(_))
    ));
    assert_eq!(positions(), original);
    temporary.monitors[0].work.right = 460;
    let Frame::Submit(fallback) = sample(&temporary, 1600)? else {
        panic!("a fitting fallback layout was refused");
    };
    assert!(app.submit_display(Some(fallback))?);
    assert!(matches!(
        owner.observe(lease, &temporary, Some(temporary.clone()), true, at(1650))?,
        Frame::Current
    ));
    println!(
        "dense_free=3/2 transient_id=held durable_positions=preserved permanent_fallback=usable true_shortage=capacity"
    );
    Ok(())
}
