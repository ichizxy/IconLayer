//! A private synthetic host has already grown, its own layer still has the
//! old width. Never move a real monitor, bind Explorer or send global input.
use super::*;
use crate::{screens::Layout, window::Window};

#[test]
fn mounted_work_area_expansion() -> AppResult<()> {
    crate::check::menus::process::private_test(|| probe::trial_host(expansion))
}

fn expansion() -> AppResult<()> {
    use crate::{ole::Host as _, screens::Monitor};
    use std::time::{Duration, Instant};
    let _sta = crate::shell::Apartment::enter()?;
    let scope = Scope::Mounted(id());
    let host = Host::find(scope)?;
    let dir = crate::fixture::fresh_dir("sync-display-change")?;
    let (a, b) = (dir.join("a"), dir.join("b"));
    for path in [&a, &b] {
        std::fs::create_dir(path).map_err(|e| e.to_string())?;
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
    let width = (r.right - r.left) / 2;
    let old = Rect {
        right: r.left + width,
        ..r
    };
    unsafe {
        SetWindowPos(
            layer,
            None,
            0,
            0,
            width,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE,
        )
    }
    .map_err(error)?;
    assert!(host.available() && lease.armed() && lease.managed_layer());
    assert!(!lease.intact());
    println!(
        "private mounted HWND width={width} expected={} host=valid armed=true full_coverage=false",
        r.right - r.left
    );
    let mut coverage = guard::Coverage {
        bounds: old,
        since: None,
    };
    let now = Instant::now();
    assert!(!coverage.check(lease, false, r, now)); // startup or trial
    assert!(!coverage.check(lease, true, old, now)); // an unrelated clip
    assert!(coverage.check(lease, true, r, now));
    assert!(!coverage.check(lease, true, r, now + Duration::from_millis(800)));
    unsafe {
        let _ = ShowWindow(host.native, SW_SHOWNOACTIVATE);
    }
    assert!(!lease.old_frame(old, r));
    unsafe {
        let _ = ShowWindow(host.native, SW_HIDE);
    }
    assert!(lease.old_frame(old, r));
    app.state.borrow_mut().resize(Layout {
        bounds: old,
        monitors: vec![Monitor {
            id: "before".into(),
            work: old,
            dpi: 96,
        }],
    })?;
    app.submit_display(current)?;
    assert!(!app.state.available() && !app.state.can_commit());
    assert!(lease.intact() && coverage.check(lease, true, r, now));
    assert!(coverage.since.is_none());
    println!(
        "unrelated_clip=denied startup_or_trial=denied stalled_at_800ms=denied native_visible=denied before_confirmation=blocked"
    );
    unsafe {
        let _ = ShowWindow(layer, SW_HIDE);
        let _ = ShowWindow(host.native, SW_SHOWNOACTIVATE);
    }
    lease.retire();
    assert!(lease.finished());
    println!("resubmitted=true full_coverage=true restored=true");
    Ok(())
}
