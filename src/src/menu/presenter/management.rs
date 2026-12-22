//! Test-only input to our own HWND on the private STA. No choice is dispatched.
use super::{
    Row, Style,
    input::Session,
    probe::{capture, ensure, inspect},
};
use crate::{
    AppResult,
    check::menus::with_keys,
    menu::{Action, Catalog, Choice},
};
use std::{
    ops::ControlFlow::{Break, Continue},
    path::Path,
};
use windows::Win32::{
    Foundation::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub(in crate::menu) fn folder_command(rows: &[Row], binding: &str) -> Option<usize> {
    super::layout::folder_command(rows, binding)
}

pub(in crate::menu) fn observe(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    style: Style,
    png: &Path,
) -> AppResult<()> {
    ensure!(crate::session::isolated());
    ensure!(rows.last().is_some_and(|r| r.forward_accelerators));
    let mut menu = Session::open(owner, at, rows, style)?;
    capture(&menu, png)?;
    ensure!(menu.press_key(&|| true, VK_END)? == Continue(()));
    ensure!(menu.stack[0].panel.layout.selected == Some(rows.len() - 1));
    ensure!(menu.press_key(&|| true, VK_RIGHT)? == Continue(()) && menu.stack.len() == 2);
    inspect(&menu.stack[0], true)?;
    capture(&menu, &png.with_extension("submenu.png"))?;
    ensure!(menu.press_key(&|| true, VK_ESCAPE)? == Continue(()));
    ensure!(menu.press_key(&|| true, VK_ESCAPE)? == Break(None));
    Ok(())
}

/// Exercise actual hit-testing in the measured popup, including a lazy
/// branch loaded only when its parent is opened. A path ending on a branch
/// captures that branch and cancels without choosing a command.
pub(in crate::menu) fn grouped(
    req: &crate::menu::Request<'_>,
    rows: &[Row],
    positions: &[usize],
    png: &Path,
    load: &super::Loader<'_, String>,
) -> AppResult<Option<usize>> {
    grouped_with_capture(req, rows, positions, Some(png), load)
}

pub(in crate::menu) fn grouped_with_capture(
    req: &crate::menu::Request<'_>,
    rows: &[Row],
    positions: &[usize],
    png: Option<&Path>,
    load: &super::Loader<'_, String>,
) -> AppResult<Option<usize>> {
    ensure!(crate::session::isolated());
    let style = Style::for_mode(req.mode).ok_or("非自绘菜单")?;
    let load = |key| load(key).map_err(crate::failure::HostError::from);
    let mut menu = Session::open(req.owner, req.at, rows, style)?.with_loader(&load);
    menu.trace_route(positions);
    let result = walk(&mut menu, positions, png);
    menu.trace_finish(result.is_err());
    result
}

fn walk(menu: &mut Session, positions: &[usize], png: Option<&Path>) -> AppResult<Option<usize>> {
    for (depth, &index) in positions.iter().enumerate() {
        ensure!(menu.stack.len() == depth + 1);
        menu.trace_target(depth, index);
        ensure!(
            menu.stack[depth]
                .panel
                .rows
                .get(index)
                .is_some_and(Row::enabled)
        );
        let preceding = menu.stack[depth].panel.rows[..index]
            .iter()
            .filter(|r| r.enabled())
            .count();
        ensure!(menu.press_key(&|| true, VK_HOME)? == Continue(()));
        for _ in 0..preceding {
            ensure!(menu.press_key(&|| true, VK_DOWN)? == Continue(()));
        }
        let panel = &menu.stack[depth].panel;
        ensure!(panel.layout.selected == Some(index));
        if let Some(png) = png {
            capture(menu, &png.with_extension(format!("{}.png", depth + 1)))?;
        }
        let r = panel.layout.bounds(index).ok_or("未显示指定菜单项")?;
        let point = crate::model::Point {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        ensure!(menu.pointer(depth, WM_LBUTTONDOWN, point)? == Continue(()));
        if let Break(result) = menu.pointer(depth, WM_LBUTTONUP, point)? {
            ensure!(depth + 1 == positions.len());
            return Ok(result);
        }
    }
    ensure!(menu.stack.len() == positions.len() + 1);
    if let Some(png) = png {
        capture(
            menu,
            &png.with_extension(format!("{}.png", menu.stack.len())),
        )?;
    }
    for _ in positions {
        ensure!(menu.press_key(&|| true, VK_ESCAPE)? == Continue(()));
    }
    ensure!(menu.press_key(&|| true, VK_ESCAPE)? == Break(None));
    Ok(None)
}

fn settings_key(menu: &mut Session) -> crate::failure::HostResult<super::input::Flow> {
    let hwnd = menu.stack.last().unwrap().hwnd;
    with_keys(&[VK_CONTROL, VK_MENU], || {
        menu.post(
            &|| true,
            hwnd,
            WM_SYSKEYDOWN,
            VK_M.0 as usize,
            1 | (1 << 29),
        )
    })
}

/// Re-enter a static route in the same popup, then accept or unwind it.
pub(in crate::menu) fn round_trip(
    owner: HWND,
    at: POINT,
    style: Style,
    rows: &[Row],
    path: &[usize],
    cancel: bool,
) -> AppResult<Option<usize>> {
    ensure!(crate::session::isolated());
    let mut menu = Session::open(owner, at, rows, style)?;
    menu.trace_route(path);
    let result = (|| {
        for (depth, &index) in path.iter().enumerate() {
            ensure!(menu.stack.len() == depth + 1);
            menu.trace_target(depth, index);
            if depth == 0 {
                ensure!(menu.press_key(&|| true, VK_HOME)? == Continue(()));
            }
            ensure!(menu.stack[depth].panel.layout.selected == Some(index));
            if depth + 1 < path.len() {
                for (key, levels) in [
                    (VK_RIGHT, depth + 2),
                    (VK_LEFT, depth + 1),
                    (VK_RIGHT, depth + 2),
                ] {
                    ensure!(menu.press_key(&|| true, key)? == Continue(()));
                    ensure!(menu.stack.len() == levels);
                    ensure!(menu.stack[depth].panel.layout.selected == Some(index));
                }
            }
        }
        if cancel {
            for level in (1..path.len()).rev() {
                ensure!(menu.press_key(&|| true, VK_ESCAPE)? == Continue(()));
                ensure!(menu.stack.len() == level);
            }
        }
        let key = if cancel { VK_ESCAPE } else { VK_RETURN };
        let Break(selected) = menu.press_key(&|| true, key)? else {
            return Err("预期菜单关闭".to_owned());
        };
        Ok(selected)
    })();
    menu.trace_finish(result.is_err());
    result
}

pub(in crate::menu) fn keyboard(
    owner: HWND,
    at: POINT,
    list: &Catalog,
    style: Style,
) -> AppResult<()> {
    ensure!(crate::session::isolated());
    let refresh = list
        .choices
        .iter()
        .position(|c| *c == Choice::Application(Action::Refresh))
        .ok_or("缺少应用刷新命令")?;
    let mut rows = list.rows.clone();
    let fake = Row {
        label: "伪造扩展\tF5".into(),
        enabled: true,
        command: Some(usize::MAX),
        ..Row::default()
    };
    rows.insert(0, fake.clone());
    rows.insert(
        1,
        Row {
            label: "桌面管理(&M)\tCtrl+Alt+M".into(),
            enabled: true,
            children: vec![Row {
                accelerator: "F5",
                ..fake
            }],
            ..Row::default()
        },
    );
    let group = rows.len() - 1;
    let open = |rows: &[Row]| Session::open(owner, at, rows, style);
    let mut menu = open(&rows)?;
    ensure!(menu.press_key(&|| true, VK_HOME)? == Continue(()));
    ensure!(menu.press_key(&|| true, VK_F5)? == Break(Some(refresh)));
    drop(menu);
    let mut menu = open(&rows)?;
    let settings = list
        .choices
        .iter()
        .position(|c| *c == Choice::Application(Action::Settings))
        .ok_or("缺少设置命令")?;
    ensure!(settings_key(&mut menu)? == Break(Some(settings)));
    drop(menu);
    let mut menu = open(&rows)?;
    ensure!(menu.press_key(&|| true, VK_END)? == Continue(()));
    ensure!(menu.press_key(&|| true, VK_RIGHT)? == Continue(()) && menu.stack.len() == 2);
    inspect(&menu.stack[1], false)?;
    ensure!(settings_key(&mut menu)? == Break(Some(settings)));
    drop(menu);
    let mut menu = open(&rows)?;
    ensure!(menu.press_key(&|| true, VK_END)? == Continue(()));
    ensure!(menu.press_key(&|| true, VK_RIGHT)? == Continue(()));
    ensure!(menu.press_key(&|| true, VK_F5)? == Break(Some(refresh)));
    drop(menu);
    for disable_parent in [true, false] {
        rows[group].enabled = !disable_parent;
        for row in &mut rows[group].children {
            if matches!(row.accelerator, "Ctrl+Alt+M" | "F5") {
                row.enabled = disable_parent;
            }
        }
        let mut menu = open(&rows)?;
        ensure!(settings_key(&mut menu)? == Continue(()));
        ensure!(menu.stack.len() == 1);
        ensure!(menu.press_key(&|| true, VK_F5)? == Continue(()));
        ensure!(menu.press_key(&|| true, VK_ESCAPE)? == Break(None));
    }
    println!(
        "style={style:?} root_F5=refresh root_CtrlAltM=settings current_level=pass disabled=blocked forged_labels=ignored commands=0"
    );
    Ok(())
}
