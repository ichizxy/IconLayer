use super::*;

#[test]
#[ignore = "100 native refresh dispatches on a private two-monitor desktop"]
fn native_refresh_consecutive_updates() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::private(run_refresh)
}

fn run_refresh() -> AppResult<()> {
    verify!(isolated());
    let fixture = Fixture::new()?;
    let dir = fixture.screens.clone();
    let p = Probe {
        window: Window::new(fixture.items(), false)?,
        dir: &dir,
    };
    let owner = p.window.hwnd;
    p.window.state.borrow_mut().single_click = false;
    verify!(observe::local(owner));
    p.show()?;
    let layout = Layout::physical()?;
    verify!(layout.monitors.len() >= 2);
    p.span(&layout)?;
    p.ready()?;
    for (id, row) in [(4, 1), (5, 3), (6, 5)] {
        p.place(id, &layout.monitors[1], row)?;
    }
    p.click(1, 0);
    p.click(5, 8);
    let native = Route {
        mode: Mode::Native,
        system: false,
    };
    let items = [1, 5].map(|i| p.window.state.borrow().items()[i].source.clone());
    probe::cancelled(Mode::Native, &items, false, || {
        verify!(native.click(&p, "files", "selection", None)?.is_none());
        Ok(())
    })?;
    let mut scene = Scene {
        fixture,
        layout,
        preview: p,
        view: None,
    };
    let baseline = scene.snapshot()?;
    baseline.log("baseline");
    for round in 1..=100 {
        let case = format!("refresh-{round}");
        let prior = scene.fixture.items();
        let adding = round % 2 == 1;
        if adding {
            scene.fixture.add()?;
        } else {
            scene.fixture.archive_witness(round)?;
        }
        let p = &scene.preview;
        Snapshot::read(p, &scene.layout, &prior)?;
        let view = native
            .click(p, &case, "view_background", Some(Action::Refresh))?
            .ok_or("刷新缺少背景视图")?;
        observe::cache(owner, scene.view, view)?;
        scene.view = Some(view);
        let actual = scene.snapshot()?;
        actual.check(&baseline, adding.then_some(Action::Refresh), &scene.layout)?;
        actual.log(&case);
        p.pump_until(|| !p.window.state.borrow().rescan_pending())?;
        scene.snapshot()?.check(&actual, None, &scene.layout)?;
    }
    verify!(Layout::physical()? == scene.layout);
    drop(scene.preview);
    verify!(!unsafe { IsWindow(Some(owner)) }.as_bool());
    observe::destroyed(scene.view.ok_or("缺少缓存视图")?)?;
    scene.fixture.check()?;
    println!(r#"{{"refresh_updates":100,"stable_after_pump":true,"windows_destroyed":true}}"#);
    Ok(())
}
