//! Exercise both observers on the same real, privately mounted HWND. Only
//! the reported display samples and the monotonic clock are synthetic.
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
        monitors: vec![Monitor {
            id: current.monitors[0].id.clone(),
            work: old,
            dpi: 96,
        }],
    };
    let mut coverage = guard::Coverage::new(Some(previous.clone()));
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
        let mut guard = guard::Coverage::new(Some(before.clone()));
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

fn consecutive_changes(lease: Binding, app: &Window, current: &Layout) -> AppResult<()> {
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut before = current.clone();
    before.monitors[0].dpi += 48;
    let owner = Transition::default();
    let mut guard = guard::Coverage::new(Some(before.clone()));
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
