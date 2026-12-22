//! Opt-in end-to-end check. Input enters the real preview WndProc. The
//! assertions below read its *rendered objects*, not a second menu model.
use super::*;
use crate::menu::{
    Action, Mode,
    probe::{
        self,
        integration::{self, Plan, View},
    },
};
use fixture::{Fixture, INITIAL, NAMES};
use observe::Snapshot;

mod fixture;
mod observe;
#[cfg(test)]
mod refresh;

#[derive(Clone, Copy)]
struct Route {
    mode: Mode,
    system: bool,
}

impl Route {
    fn name(self) -> String {
        format!(
            "{}{}",
            self.mode.name(),
            if self.system { "-system" } else { "" }
        )
    }

    fn click(
        self,
        p: &Probe<'_>,
        case: &str,
        source: &'static str,
        action: Option<Action>,
    ) -> AppResult<Option<View>> {
        let before = p.window.state.borrow().items().len();
        let plan = Plan {
            mode: self.mode,
            native: crate::menu::presenter::Style::for_mode(self.mode).is_none() || self.system,
            source,
            action,
            before,
        };
        p.window.start_theme(self.mode);
        let trigger = || p.right((source == "selection").then_some(1), false);
        println!(r#"{{"integration":"right_click","case":"{case}"}}"#);
        let view = integration::drive(p.window.hwnd, plan, || {
            if crate::menu::presenter::Style::for_mode(self.mode).is_none() {
                trigger()
            } else {
                let tag = if self.system {
                    Some("system")
                } else {
                    action.and_then(integration::tag)
                };
                probe::drive(p.dir, case, tag, None, trigger)?;
                verify!(p.dir.join(format!("{case}.png")).is_file());
                Ok(())
            }
        })?;
        verify!(p.window.theme() == self.mode);
        Ok(view)
    }
}

struct Scene<'a> {
    fixture: Fixture,
    layout: Layout,
    preview: Probe<'a>,
    view: Option<View>,
}

impl Scene<'_> {
    fn snapshot(&self) -> AppResult<Snapshot> {
        self.fixture.check()?;
        Snapshot::read(&self.preview, &self.layout, &self.fixture.items())
    }

    fn check(
        &mut self,
        route: Route,
        case: &str,
        action: Option<Action>,
        fallback: bool,
    ) -> AppResult<()> {
        let before = self.snapshot()?;
        // Stage a change without pumping. First cancel must *not* consume
        // it. Only the next, explicitly dispatched command may rescan it.
        let p = &self.preview;
        if action == Some(Action::Refresh) {
            let items = self.fixture.items();
            self.fixture.add()?;
            let control = format!("{case}-cancel");
            let view = route
                .click(p, &control, "view_background", None)?
                .ok_or("缺少刷新对照的视图")?;
            observe::cache(p.window.hwnd, self.view, view)?;
            self.fixture.check()?;
            let unchanged = Snapshot::read(p, &self.layout, &items)?;
            unchanged.check(&before, None, &self.layout)?;
            unchanged.log(&control);
            self.view = Some(view);
        }
        let source = if fallback {
            "folder_background"
        } else {
            "view_background"
        };
        let view = route.click(p, case, source, action)?;
        if fallback {
            verify!(view.is_none());
            observe::destroyed(self.view.ok_or("故障注入前无已缓存视图")?)?;
            println!(r#"{{"integration":"fallback","destroyed":true}}"#);
        } else {
            observe::cache(p.window.hwnd, self.view, view.ok_or("缺少背景视图")?)?;
        }
        self.view = view;
        let after = self.snapshot()?;
        after.log(case);
        after.check(&before, action, &self.layout)?;
        Ok(())
    }
}

pub fn run() -> AppResult<()> {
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
    verify!(unsafe { IsWindowVisible(owner) }.as_bool());
    let layout = Layout::physical()?;
    if layout.monitors.len() < 2 {
        return Err("需要两台物理显示器验证跨屏选择和分屏排列".into());
    }
    for (index, m) in layout.monitors.iter().take(2).enumerate() {
        let r = m.work;
        println!(
            r#"{{"integration":"physical","screen":{index},"work":[{},{},{},{}],"dpi":{}}}"#,
            r.left, r.top, r.right, r.bottom, m.dpi
        );
    }
    p.span(&layout)?;
    p.ready()?;
    for (id, row) in [(4, 1), (5, 3), (6, 5)] {
        p.place(id, &layout.monitors[1], row)?;
    }
    p.click(1, 0);
    p.click(5, 8);
    verify!(p.selected() == [1, 5] && p.frame(5).focused);
    let native = Route {
        mode: Mode::Native,
        system: false,
    };
    let items = [1, 5].map(|i| p.window.state.borrow().items()[i].source.clone());
    // Right-click the *other* member. This intentionally separates focus
    // (1) from range anchor (5) before every subsequent background gesture.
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
    scene.snapshot()?.log("files");
    scene.check(native, "cold", None, false)?;
    scene.check(native, "reuse", None, false)?;
    scene.check(native, "fallback", None, true)?;
    scene.check(native, "recovered", None, false)?;
    let prior = scene.snapshot()?;
    integration::dynamic(owner, &dir, || scene.preview.right(None, false))?;
    scene.snapshot()?.check(&prior, None, &scene.layout)?;
    for route in [
        native,
        Route {
            mode: Mode::Builtin,
            system: false,
        },
        Route {
            mode: Mode::Custom,
            system: false,
        },
        Route {
            mode: Mode::Builtin,
            system: true,
        },
        Route {
            mode: Mode::Custom,
            system: true,
        },
    ] {
        for action in [Action::ByName, Action::ByType, Action::Refresh] {
            let case = format!(
                "{}-{}",
                route.name(),
                integration::tag(action).ok_or("未知操作")?
            );
            scene.check(route, &case, Some(action), false)?;
            if crate::menu::presenter::Style::for_mode(route.mode).is_none()
                && action != Action::Refresh
            {
                scene.preview.ready()?;
                scene.preview.capture(&format!("{case}.png"))?;
            }
        }
    }
    let last = scene.snapshot()?;
    scene
        .preview
        .pump_until(|| !scene.preview.window.state.borrow().rescan_pending())?;
    scene.snapshot()?.check(&last, None, &scene.layout)?;
    verify!(scene.fixture.items().len() == NAMES.len() && Layout::physical()? == scene.layout);
    let cached = scene.view.ok_or("收尾缺少视图")?;
    drop(scene.preview);
    verify!(!unsafe { IsWindow(Some(owner)) }.as_bool());
    observe::destroyed(cached)?;
    scene.fixture.check()?;
    println!(
        r#"{{"integration":"complete","routes":5,"refresh_witnesses":{},"stable_after_pump":true,"windows_destroyed":true}}"#,
        NAMES.len() - INITIAL
    );
    Ok(())
}
