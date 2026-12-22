//! A real hidden preview HWND spanning physical monitors. It is never
//! attached to Explorer. Direct calls into its registered IDropTarget test
//! the same Shell objects as a real drag, without moving the user's pointer.
use super::{actions::*, *};
use crate::fixture::ShellSamples as Fixture;
use crate::{model::Mods, ole::Host, snapshot};
use std::{ffi::OsString, fs};
use windows::Win32::Graphics::Gdi::{ClientToScreen, MONITOR_DEFAULTTONULL, MonitorFromPoint};

impl Probe<'_> {
    fn client(&self, p: Point) -> Point {
        let r = self.window.state.borrow().canvas.bounds;
        Point {
            x: p.x - r.left,
            y: p.y - r.top,
        }
    }

    pub(super) fn span(&self, layout: &Layout) -> AppResult<()> {
        let hwnd = self.window.hwnd;
        let b = layout.bounds;
        let mut origin = POINT::default();
        let mut outer = RECT::default();
        let mut inner = RECT::default();
        unsafe {
            GetWindowRect(hwnd, &mut outer).map_err(crate::shell::error)?;
            GetClientRect(hwnd, &mut inner).map_err(crate::shell::error)?;
            ClientToScreen(hwnd, &mut origin)
                .ok()
                .map_err(crate::shell::error)?;
            SetWindowPos(
                hwnd,
                None,
                b.left + outer.left - origin.x,
                b.top + outer.top - origin.y,
                b.right - b.left + outer.right - outer.left - inner.right,
                b.bottom - b.top + outer.bottom - outer.top - inner.bottom,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
            .map_err(crate::shell::error)?;
            origin = POINT::default();
            ClientToScreen(hwnd, &mut origin)
                .ok()
                .map_err(crate::shell::error)?;
        }
        verify!((origin.x, origin.y) == (b.left, b.top));
        self.relayout(layout.clone())
    }

    fn begin(&self, selected: &[usize], destination: Point) -> AppResult<Vec<OsString>> {
        let start = center(self.frame(selected[0]).icon);
        let mut s = self.window.state.borrow_mut();
        for (index, &id) in selected.iter().enumerate() {
            let at = center(
                s.desktop
                    .frames()
                    .into_iter()
                    .find(|f| f.id == id && !f.ghost)
                    .ok_or("缺少拖动图标")?
                    .icon,
            );
            s.desktop.down(
                at,
                Mods {
                    ctrl: index != 0,
                    shift: false,
                },
            );
            s.desktop.up(at);
        }
        s.desktop.down(start, Mods::default());
        s.desktop.move_to(destination);
        verify!(s.desktop.dragging() && s.desktop.selection().eq(selected.iter().copied()));
        Ok(selected
            .iter()
            .map(|&id| s.items()[id].source.clone())
            .collect())
    }

    pub(super) fn place(&self, id: usize, m: &Monitor, row: i32) -> AppResult<()> {
        let area = m.work;
        let p = Point {
            x: area.left + (area.right - area.left) * 2 / 3,
            y: area.top + (area.bottom - area.top) * row / 6,
        };
        verify!(self.window.state.borrow().desktop.hit(p).is_none());
        let names = self.begin(&[id], p)?;
        let preview = self
            .frames()
            .into_iter()
            .find(|f| f.id == id && f.ghost)
            .ok_or("未绘制布局预览")?
            .icon;
        verify!(center(preview).x.abs_diff(p.x) <= 1 && center(preview).y.abs_diff(p.y) <= 1);
        let expected = self
            .window
            .state
            .borrow()
            .desktop
            .grid_centers()
            .filter(|&c| area.contains(c))
            .min_by_key(|c| i64::from(c.x - p.x).pow(2) + i64::from(c.y - p.y).pow(2))
            .ok_or("目标屏幕无网格")?;
        self.window
            .controller
            .check_layout(&names, self.client(p))?;
        let frame = self.frame(id);
        verify!(frame.selected && area.contains(center(frame.icon)));
        verify!(frame.icon.left + (frame.icon.right - frame.icon.left) / 2 == expected.x);
        verify!(frame.icon.top + (frame.icon.bottom - frame.icon.top) / 2 == expected.y);
        verify!(frame.dpi == m.dpi && self.frames().iter().all(|f| !f.ghost));
        Ok(())
    }

    pub(super) fn deliver(
        &self,
        ids: &[usize],
        target: usize,
        copy: bool,
        cross: bool,
    ) -> AppResult<Vec<OsString>> {
        let start = center(self.frame(ids[0]).icon);
        let to = center(self.frame(target).icon);
        let handle =
            |p: Point| unsafe { MonitorFromPoint(POINT { x: p.x, y: p.y }, MONITOR_DEFAULTTONULL) };
        verify!(!handle(start).is_invalid() && !handle(to).is_invalid());
        verify!((handle(start) != handle(to)) == cross);
        let before: Vec<_> = self
            .window
            .state
            .borrow()
            .items()
            .iter()
            .map(|i| snapshot::stamp(&i.source))
            .collect();
        let names = self.begin(ids, to)?;
        let client = self.client(to);
        let s = &self.window.state;
        verify!(
            s.hit(client, true)
                == crate::ole::Hit::Shell(s.borrow().items()[target].source.clone())
        );
        self.window
            .controller
            .check_target(&names, client, copy, || {
                verify!(self.frame(target).hot && self.frames().iter().all(|f| !f.ghost));
                Ok(())
            })?;
        s.borrow_mut().desktop.cancel();
        verify!(
            self.selected() == ids
                && !self.frame(target).hot
                && self.frames().iter().all(|f| !f.ghost)
        );
        for &id in ids {
            verify!(snapshot::stamp(&s.borrow().items()[id].source) == before[id]);
        }
        verify!(center(self.frame(ids[0]).icon) == start && center(self.frame(target).icon) == to);
        println!(
            "PASS registered target source={start:?} destination={to:?} cross={cross} copy={copy}"
        );
        Ok(names)
    }
}

fn blank_target(input: &Path, case: &str) -> AppResult<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
    let parent = input.parent().ok_or("缺少入站夹具目录")?;
    let dir = parent.join(case);
    let saved = parent.join(format!("{case}-saved"));
    fs::create_dir(&dir).map_err(io)?;
    let marker = dir.join("选中.txt");
    fs::write(&marker, b"original").map_err(io)?;
    let original = snapshot::Bound::directory(&dir)?;
    let source = snapshot::Bound::capture(input)?;
    let redirect = matches!(case, "blank-unresolved-before" | "blank-redirected-after");
    let public = parent.join(format!("{case}-public"));
    let missing = parent.join(format!("{case}-unavailable"));
    let window = if redirect {
        fs::create_dir(&public).map_err(io)?;
        Window::isolated_roots(&dir, &public, Vec::new())?
    } else {
        Window::new(
            vec![Item {
                name: "选中.txt".into(),
                source: marker.clone().into(),
            }],
            false,
        )?
    };
    let p = Probe {
        window,
        dir: parent,
    };
    let held = p.window.state.borrow().root();
    verify!(held.source == original.source && held.version == original.version);
    p.window.state.borrow_mut().single_click = false;
    p.click(0, 0);
    let at = Point { x: 230, y: 100 };
    p.mouse(WM_MOUSEMOVE, at, 0);
    let initial = p.frames();
    verify!(p.selected() == [0] && p.frame(0).focused);
    verify!(p.window.state.borrow().desktop.hit(at).is_none());
    let controller = &p.window.controller;
    let rejected = || p.window.state.hit(at, false) == crate::ole::Hit::Reject;
    verify!(rejected());
    controller.check_rejected(&source.source, at, None)?;
    let replace = || {
        fs::rename(&dir, &saved).map_err(io)?;
        fs::create_dir(&dir).map_err(io)?;
        verify!(original.validate().is_err());
        verify!(rejected());
        Ok(())
    };
    let change_locator = |target: Option<&Path>| {
        p.window.check_redirect(target)?;
        // A is still healthy. Only its role as the desktop changed.
        original.validate()?;
        verify!(held.validate().is_err() && rejected());
        Ok(())
    };
    let accept = case == "blank-original";
    p.window.check_blank(input, || {
        verify!(p.window.state.hit(at, false) == crate::ole::Hit::Root(held.clone()));
        match case {
            "blank-original" => {
                controller.check_incoming(std::slice::from_ref(&source.source), at, || Ok(()))
            }
            "blank-replaced-before" => {
                replace()?;
                controller.check_rejected(&source.source, at, None)
            }
            "blank-replaced-after" => controller.check_rejected(&source.source, at, Some(&replace)),
            "blank-unresolved-before" => {
                change_locator(None)?;
                controller.check_rejected(&source.source, at, None)
            }
            "blank-redirected-after" => controller.check_rejected(
                &source.source,
                at,
                Some(&|| change_locator(Some(&missing))),
            ),
            _ => Err("未知空白投放场景".into()),
        }
    })?;
    p.no_error()?;
    verify!(rejected() && !controller.active() && unsafe { GetCapture() }.is_invalid());
    verify!(p.frames() == initial && p.window.state.borrow().desktop.selection_anchor() == Some(0));
    source.validate()?;
    verify!(fs::read(input).map_err(io)? == b"incoming");
    let count = |path: &Path| -> AppResult<usize> {
        fs::read_dir(path)
            .map_err(io)?
            .try_fold(0, |n, e| e.map(|_| n + 1).map_err(io))
    };
    let actual = count(&dir)?;
    let expected = if accept { 2 } else { usize::from(redirect) };
    verify!(actual == expected);
    if accept {
        original.validate()?;
        verify!(fs::read(marker).map_err(io)? == b"original");
        verify!(fs::read(dir.join(input.file_name().unwrap())).map_err(io)? == b"incoming");
    } else if redirect {
        original.validate()?;
        verify!(fs::read(marker).map_err(io)? == b"original" && count(&public)? == 0);
        verify!(!missing.try_exists().map_err(io)? && held.validate().is_err());
    } else {
        verify!(
            count(&saved)? == 1 && fs::read(saved.join("选中.txt")).map_err(io)? == b"original"
        );
    }
    let root = parent.file_name().unwrap().to_string_lossy();
    println!(
        r#"{{"scope":"owned_hwnd","route":"{case}","preview_refused":true,"expected_count":{expected},"actual_count":{actual},"selection":[0],"capture":false,"status":"pass","evidence":"target/{root}/{case}"}}"#
    );
    Ok(())
}

pub fn run() -> AppResult<()> {
    let fixture = Fixture::new()?;
    let p = fixture.probe()?;
    let physical = Layout::physical()?;
    println!("Physical: {physical:?}");
    p.span(&physical)?;
    // Keep both data sources on the primary monitor, move the targets as
    // real layout-only drops. Evidence is based on the returned files/argv.
    for (n, monitor) in physical.monitors.iter().take(2).enumerate() {
        let label = if n == 0 { "same" } else { "cross" };
        for (row, id) in [(1, EXE), (3, LINK), (5, FOLDER)] {
            p.place(id, monitor, row)?;
        }
        let id = if n == 0 { FILE } else { OTHER };
        p.deliver(&[id], FOLDER, true, n != 0)?;
        let dest = fixture.folder.join(&fixture.items[id].name);
        verify!(fs::read(&dest).map_err(io)? == fs::read(&fixture.items[id].source).map_err(io)?);
        for target in [EXE, LINK] {
            let _locks = crate::fixture::witness::gate(&fixture.items[target].source)?;
            let paths = p.deliver(&[FILE, OTHER], target, false, n != 0)?;
            fixture.verify(&format!("{label}-{target}"), target == LINK, &paths)?;
        }
        p.ready()?;
        p.capture(&format!("physical-{label}.png"))?;
        println!(
            r#"{{"scope":"physical","route":"{label}","dpi":{},"folder":true,"exe":true,"lnk":true}}"#,
            monitor.dpi
        );
    }
    let incoming = fixture.dir.join("外部来源.txt");
    fs::write(&incoming, b"incoming").map_err(io)?;
    let sync = crate::fixture::fresh_dir("sync-cross")?;
    let _lease = snapshot::Bound::directory(&sync)?.lock_directory()?;
    let external = sync.join("外部来源.txt");
    fs::write(&external, b"incoming").map_err(io)?;
    for (case, input) in [
        ("blank-original", &incoming),
        ("blank-replaced-before", &incoming),
        ("blank-replaced-after", &incoming),
        ("blank-unresolved-before", &external),
        ("blank-redirected-after", &external),
    ] {
        if let Err(error) = blank_target(input, case) {
            println!(
                r#"{{"scope":"owned_hwnd","route":"{case}","reason":{error:?},"status":"fail"}}"#
            );
            return Err(error);
        }
    }
    let to = p.client(center(p.frame(FOLDER).icon));
    verify!(p.window.state.hit(to, false) == crate::ole::Hit::Reject);
    p.window.check_incoming(
        &fixture.folder,
        &[incoming.clone().into_os_string()],
        to,
        || {
            verify!(p.frame(FOLDER).hot && p.frames().iter().all(|f| !f.ghost));
            p.capture("incoming-hot.png")
        },
    )?;
    verify!(!p.frame(FOLDER).hot && p.window.state.hit(to, false) == crate::ole::Hit::Reject);
    verify!(
        fs::read(incoming).map_err(io)? == b"incoming"
            && fs::read(fixture.folder.join("外部来源.txt")).map_err(io)? == b"incoming"
    );
    println!(
        "PASS Host: actual DragOver highlights, file received only in private fixture, source intact"
    );
    p.window.check_error()?;
    crate::model::check_scenarios()?;
    if physical.monitors.len() < 2 {
        println!(
            r#"{{"scope":"physical","route":"cross","status":"blocked","reason":"second_monitor_required"}}"#
        );
        return Err("缺少第二台物理显示器，无法完成跨屏验证".into());
    }
    Ok(())
}
