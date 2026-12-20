//! Exercise only our own live windows. Query the published MSAA interface,
//! not its backing struct; WM_PRINTCLIENT records content, not composition.
use super::{
    Row, access,
    input::{Flow, Session},
    window::Popup,
};
use crate::{AppResult, model::Point, pixels::Dib, shell::error};
use std::{
    ops::ControlFlow::{Break, Continue},
    path::Path,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    System::Variant::VARIANT,
    UI::{
        Accessibility::*, Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

macro_rules! ensure {
    ($condition:expr) => {
        if !$condition {
            return Err(format!(
                "popup check at {}:{}: {}",
                file!(),
                line!(),
                stringify!($condition)
            ));
        }
    };
}
pub(super) use ensure;

fn number(value: windows::core::Result<VARIANT>) -> AppResult<u32> {
    i32::try_from(&value.map_err(error)?)
        .map(|v| v as u32)
        .map_err(error)
}

pub(super) fn inspect(popup: &Popup, expanded: bool) -> AppResult<IAccessible> {
    let p = &popup.panel;
    let reader = access::query(popup.hwnd, OBJID_CLIENT).map_err(error)?;
    unsafe {
        ensure!(reader.accChildCount().map_err(error)? as usize == p.rows.len());
        ensure!(number(reader.get_accRole(&0.into()))? == ROLE_SYSTEM_MENUPOPUP);
        ensure!(!reader.get_accName(&0.into()).map_err(error)?.is_empty());
        for (i, row) in p.rows.iter().enumerate() {
            let child = ((i + 1) as i32).into();
            let role = number(reader.get_accRole(&child))?;
            if row.separator() {
                ensure!(role == ROLE_SYSTEM_SEPARATOR);
                continue;
            }
            ensure!(role == ROLE_SYSTEM_MENUITEM);
            let name = reader.get_accName(&child).map_err(error)?.to_string();
            ensure!(!name.is_empty() && name == row.caption().0);
            let state = number(reader.get_accState(&child))?;
            let selected = p.layout.selected == Some(i);
            ensure!((state & STATE_SYSTEM_UNAVAILABLE.0 == 0) == row.enabled());
            ensure!((state & STATE_SYSTEM_CHECKED != 0) == row.checked);
            ensure!((state & STATE_SYSTEM_DEFAULT != 0) == row.default_item);
            if row.radio {
                ensure!(
                    reader
                        .get_accDescription(&child)
                        .map_err(error)?
                        .to_string()
                        == "单选菜单项"
                );
            }
            let shortcut = reader
                .get_accKeyboardShortcut(&child)
                .map_err(error)?
                .to_string();
            if !row.accelerator.is_empty() {
                ensure!(shortcut == row.accelerator);
            } else if let Some(key) = row.caption().1 {
                ensure!(shortcut == format!("Alt+{key}"));
            }
            let action = reader
                .get_accDefaultAction(&child)
                .map_err(error)?
                .to_string();
            ensure!(
                action
                    == if !row.enabled() {
                        ""
                    } else if row.submenu() {
                        "展开"
                    } else {
                        "执行"
                    }
            );
            ensure!((state & STATE_SYSTEM_SELECTED != 0) == selected);
            ensure!((state & STATE_SYSTEM_FOCUSED != 0) == (selected && !expanded));
            ensure!((state & STATE_SYSTEM_HASPOPUP != 0) == row.submenu());
            if row.submenu() {
                let bit = if selected && expanded {
                    STATE_SYSTEM_EXPANDED
                } else {
                    STATE_SYSTEM_COLLAPSED
                };
                ensure!(state & STATE_SYSTEM_HASPOPUP != 0 && state & bit != 0);
            }
            if let Some(r) = p.layout.bounds(i) {
                let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
                reader
                    .accLocation(&mut x, &mut y, &mut w, &mut h, &child)
                    .map_err(error)?;
                ensure!((x, y, x + w, y + h) == (r.left, r.top, r.right, r.bottom));
                ensure!(number(reader.accHitTest(x + w / 2, y + h / 2))? == (i + 1) as u32);
            } else {
                ensure!(state & STATE_SYSTEM_OFFSCREEN.0 != 0);
            }
        }
        if let Some(i) = p.layout.selected {
            ensure!(number(reader.accSelection())? == (i + 1) as u32);
        }
        if !expanded {
            ensure!(number(reader.accFocus())? == p.layout.selected.map_or(0, |i| (i + 1) as u32));
        } else {
            ensure!(
                reader.accFocus().map_err(error)?.vt() == windows::Win32::System::Variant::VT_EMPTY
            );
        }
    }
    Ok(reader)
}

pub(super) fn capture(menu: &Session, path: &Path) -> AppResult<()> {
    let popup = menu.stack.last().ok_or("菜单尚未显示")?;
    let hwnd = popup.hwnd;
    let panel = &popup.panel;
    let area = panel.layout.area;
    let work = menu.work;
    let mut r = RECT::default();
    let mut alpha = 255u8;
    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
    let mut dib = Dib::new(area.right - area.left, area.bottom - area.top)?;
    unsafe {
        GetWindowRect(hwnd, &mut r).map_err(error)?;
        ensure!(popup.valid()? && IsWindowVisible(hwnd).as_bool());
        ensure!(
            (r.left, r.top, r.right, r.bottom) == (area.left, area.top, area.right, area.bottom)
        );
        ensure!(
            r.left >= work.left
                && r.top >= work.top
                && r.right <= work.right
                && r.bottom <= work.bottom
        );
        ensure!(GetDpiForWindow(hwnd) == panel.layout.scale.dpi);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        ensure!(ex & WS_EX_NOACTIVATE.0 != 0);
        if let Some(expected) = popup.alpha {
            GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags))
                .map_err(error)?;
            ensure!(flags == LWA_ALPHA && alpha == expected && alpha < 255);
        } else {
            ensure!(ex & WS_EX_LAYERED.0 == 0);
        }
        SendMessageW(
            hwnd,
            WM_PRINTCLIENT,
            Some(WPARAM(dib.dc.0 as _)),
            Some(LPARAM(PRF_CLIENT as _)),
        );
    }
    let image = dib.image();
    let (mut dark, mut light) = (255, 0);
    for pixel in &image.data {
        let y = ((pixel >> 16 & 255) * 3 + (pixel >> 8 & 255) * 6 + (pixel & 255)) / 10;
        dark = dark.min(y);
        light = light.max(y);
    }
    ensure!(light - dark >= 100);
    inspect(popup, false)?;
    let relative = path
        .strip_prefix(crate::fixture::target()?)
        .map_err(|_| "截图必须位于夹具目录")?;
    ensure!(path.symlink_metadata().is_err());
    image.save(path)?;
    let name = relative.to_string_lossy().replace('\\', "/");
    let provider = menu.skin.style.0.name();
    let (left, top, width, height, dpi) = (r.left, r.top, dib.w, dib.h, panel.layout.scale.dpi);
    let (depth, rows) = (menu.stack.len(), panel.rows.len());
    println!(
        r#"{{"check":"popup","provider":"{provider}","scope":"owned_hwnd","level":{depth},"rows":{rows},"dpi":{dpi},"xywh":[{left},{top},{width},{height}],"window_alpha":{alpha},"msaa":"pass","capture":"WM_PRINTCLIENT","evidence":"target/{name}","status":"pass"}}"#
    );
    Ok(())
}

pub(in crate::menu) fn route(rows: &[Row], target: usize, path: &mut Vec<usize>) -> bool {
    for (i, row) in rows.iter().enumerate().filter(|(_, row)| row.enabled()) {
        path.push(i);
        if row.command == Some(target) || route(&row.children, target, path) {
            return true;
        }
        path.pop();
    }
    false
}

#[cfg(test)]
pub(super) use crate::check::menus::with_keys;

// The standalone check command runs outside the test harness. Set only
// its private STA's modifiers for this input and restore them on error too.
#[cfg(not(test))]
pub(super) fn with_keys<T>(
    down: &[VIRTUAL_KEY],
    send: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    ensure!(crate::check::isolated());
    let mut old = [0; 256];
    unsafe { GetKeyboardState(&mut old) }.map_err(error)?;
    let mut keys = old;
    for key in [
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
    ] {
        keys[key.0 as usize] &= 0x7f;
    }
    for key in down {
        keys[key.0 as usize] |= 128;
    }
    if keys == old {
        return send();
    }
    unsafe { SetKeyboardState(&keys) }.map_err(error)?;
    let result = send();
    unsafe { SetKeyboardState(&old) }.map_err(error)?;
    result
}

impl Session<'_> {
    pub(super) fn post(
        &mut self,
        valid: &dyn Fn() -> bool,
        to: HWND,
        message: u32,
        w: usize,
        l: isize,
    ) -> AppResult<Flow> {
        ensure!(self.stack.iter().any(|p| p.hwnd == to));
        unsafe { PostMessageW(Some(to), message, WPARAM(w), LPARAM(l)) }.map_err(error)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let (received, flow) = self.step(valid)?;
            if received
                .is_some_and(|m| (m.hwnd, m.message, m.wParam.0, m.lParam.0) == (to, message, w, l))
            {
                return Ok(flow);
            }
            if flow.is_break() {
                let mut head = MSG::default();
                unsafe {
                    let _ = PeekMessageW(&mut head, None, 0, 0, PM_NOREMOVE);
                }
                let focused = unsafe { GetFocus() } == self.owner;
                let visible = self.stack.iter().all(|p| p.valid() == Ok(true));
                return Err(format!(
                    "验收交互被中断，拒绝执行：发送 {message:x}/{w:x}，回读 {:?}，队首 {:x}，聚焦 {focused}，显示 {visible}，会话 {}",
                    received.map(|m| m.message),
                    head.message,
                    valid()
                ));
            }
        }
        Err("验收输入超时，拒绝执行".into())
    }

    pub(super) fn press_key(
        &mut self,
        valid: &dyn Fn() -> bool,
        key: VIRTUAL_KEY,
    ) -> AppResult<Flow> {
        let hwnd = self.stack.last().unwrap().hwnd;
        with_keys(&[], || {
            self.post(valid, hwnd, WM_KEYDOWN, key.0 as usize, 1)
        })
    }

    pub(super) fn pointer(&mut self, level: usize, kind: u32, point: Point) -> AppResult<Flow> {
        let p = &self.stack[level];
        let x = (point.x - p.panel.layout.area.left) as u16 as u32;
        let y = (point.y - p.panel.layout.area.top) as u16 as u32;
        self.post(
            &|| true,
            p.hwnd,
            kind,
            usize::from(kind == WM_LBUTTONDOWN),
            (x | (y << 16)) as isize,
        )
    }
}

/// Same popup, same loader: close the provider page when Left collapses it.
pub(in crate::menu) fn exercise_reopen(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    style: super::Style,
    valid: &dyn Fn() -> bool,
    png: &Path,
    page: (&super::Loader<'_>, &dyn Fn(usize) -> AppResult<()>),
) -> AppResult<Option<usize>> {
    ensure!(crate::check::isolated() && valid());
    let (load, close) = page;
    let mut menu = Session::open(owner, at, rows, style)?
        .with_loader(load)
        .with_close(close);
    let root = menu.stack[0].hwnd;
    ensure!(menu.press_key(valid, VK_END)? == Continue(()));
    capture(&menu, png)?;
    for attempt in 0..2 {
        ensure!(menu.press_key(valid, VK_RIGHT)? == Continue(()));
        ensure!(menu.stack.len() == 2 && menu.stack[0].hwnd == root);
        capture(&menu, &png.with_extension(format!("child-{attempt}.png")))?;
        if attempt == 0 {
            ensure!(menu.press_key(valid, VK_LEFT)? == Continue(()));
            ensure!(menu.stack.len() == 1 && menu.stack[0].hwnd == root);
        }
    }
    let Break(choice) = menu.press_key(valid, VK_RETURN)? else {
        return Err("重新展开后未选择命令".into());
    };
    drop(menu);
    ensure!(unsafe { GetFocus() } == owner && unsafe { GetCapture() }.is_invalid());
    Ok(choice)
}

pub(super) fn drive(
    mut menu: Session,
    valid: &dyn Fn() -> bool,
    select: Option<usize>,
    png: &Path,
) -> AppResult<Option<usize>> {
    let owner = menu.owner;
    let result = if let Some(cmd) = crate::check::operations::take_key() {
        use crate::operations::Command::*;
        // Submit to the actual, visible popup with a *different* row focused.
        ensure!(menu.press_key(valid, VK_HOME)? == Continue(()));
        capture(&menu, png)?;
        let (key, modifiers): (_, &[VIRTUAL_KEY]) = match cmd {
            Rename => (VK_F2, &[]),
            Undo => (VK_Z, &[VK_CONTROL]),
            Redo => (VK_Y, &[VK_CONTROL]),
            PasteLink => (VK_V, &[VK_CONTROL, VK_MENU]),
            _ => return Err("无效菜单按键".into()),
        };
        let w = menu.stack[0].hwnd;
        let alt = modifiers.contains(&VK_MENU);
        let msg = if alt { WM_SYSKEYDOWN } else { WM_KEYDOWN };
        let bits = if alt { 1 | (1 << 29) } else { 1 };
        let flow = with_keys(modifiers, || {
            ensure!(menu.post(valid, w, msg, key.0 as usize, bits | (1 << 30))? == Continue(()));
            menu.post(valid, w, msg, key.0 as usize, bits)
        })?;
        if select.is_none() {
            ensure!(flow == Continue(()));
            menu.press_key(valid, VK_ESCAPE)?
        } else {
            flow
        }
    } else if let Some(target) = select {
        let mut path = Vec::new();
        // Walk only the provider's prepared path. Looking for a test command
        // must never initialize unrelated third-party submenus.
        ensure!(route(&menu.stack[0].panel.rows, target, &mut path));
        for (level, i) in path.into_iter().enumerate() {
            if level > 0 {
                ensure!(menu.press_key(valid, VK_RIGHT)? == Continue(()));
                inspect(&menu.stack[level - 1], true)?;
            }
            ensure!(menu.stack.len() == level + 1);
            let preceding = menu.stack[level].panel.rows[..i]
                .iter()
                .filter(|row| row.enabled())
                .count();
            ensure!(menu.press_key(valid, VK_HOME)? == Continue(()));
            for _ in 0..preceding {
                ensure!(menu.press_key(valid, VK_DOWN)? == Continue(()));
            }
            ensure!(menu.stack[level].panel.layout.selected == Some(i));
            if level == 0 {
                capture(&menu, png)?;
            } else {
                capture(&menu, &png.with_extension(format!("{}.png", level + 1)))?;
            }
        }
        menu.press_key(valid, VK_RETURN)?
    } else {
        capture(&menu, png)?;
        menu.press_key(valid, VK_ESCAPE)?
    };
    let Break(choice) = result else {
        return Err("菜单未在预定按键关闭".into());
    };
    ensure!(choice == select);
    drop(menu);
    ensure!(unsafe { GetFocus() } == owner && unsafe { GetCapture() }.is_invalid());
    Ok(choice)
}

#[test]
#[ignore = "private non-input desktop, real MSAA and popup message pump"]
fn private_input_access() -> AppResult<()> {
    use super::Style;
    use desktop_settings::Mode;
    crate::fixture::project_target()?;
    crate::settings::private_session(|owner| {
        ensure!(crate::check::isolated());
        unsafe {
            let _ = ShowWindow(owner, SW_SHOWNORMAL);
            if !IsWindowVisible(owner).as_bool() {
                let _ = ShowWindow(owner, SW_SHOWNORMAL);
            }
            let _ = SetFocus(Some(owner));
        }
        let mut rows: Vec<_> = (0..160)
            .map(|i| Row {
                label: format!("项目 {i}(&A)"),
                enabled: true,
                command: Some(i),
                ..Default::default()
            })
            .collect();
        rows.push(Row {
            label: "排序(&S)".into(),
            enabled: true,
            lazy: Some(77),
            ..Default::default()
        });
        let loads = std::cell::Cell::new(0);
        let closes = std::cell::Cell::new(0);
        let load = |id| {
            ensure!(id == 77);
            loads.set(loads.get() + 1);
            Ok(vec![Row {
                label: "名称(&N)".into(),
                enabled: true,
                command: Some(200 + loads.get()),
                radio: true,
                checked: true,
                default_item: true,
                ..Default::default()
            }])
        };
        let close = |id| {
            ensure!(id == 77);
            closes.set(closes.get() + 1);
            Ok(())
        };
        let mut m = Session::open(owner, POINT { x: 30, y: 30 }, &rows, Style(Mode::Custom))?
            .with_loader(&load)
            .with_close(&close);
        let root = inspect(&m.stack[0], false)?;
        let center = |i| {
            let r = m.stack[0].panel.layout.item(i);
            Point {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            }
        };
        let (a, b) = (center(0), center(1));
        for (kind, at) in [
            (WM_LBUTTONDOWN, a),
            (WM_MOUSEMOVE, b),
            (WM_MOUSEMOVE, a),
            (WM_LBUTTONUP, a),
        ] {
            ensure!(m.pointer(0, kind, at)? == Continue(()));
        }
        for i in [1, 2] {
            ensure!(m.press_key(&|| true, VK_A)? == Continue(()));
            ensure!(m.stack[0].panel.layout.selected == Some(i));
        }
        unsafe { root.accSelect(SELFLAG_TAKEFOCUS as i32, &161.into()) }.map_err(error)?;
        let pump = |m: &mut Session| {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let (msg, flow) = m.step(&|| true)?;
                if msg.is_some_and(|msg| msg.message == access::ACTION) {
                    return Ok(flow);
                }
                ensure!(flow == Continue(()) && Instant::now() < deadline);
            }
        };
        ensure!(pump(&mut m)? == Continue(()));
        let location = m.stack[0].panel.layout.bounds(160);
        ensure!(location.is_some());
        for (n, key) in [(1, VK_ESCAPE), (2, VK_LEFT)] {
            ensure!(m.press_key(&|| true, VK_RIGHT)? == Continue(()));
            ensure!(m.stack.len() == 2 && loads.get() == n);
            inspect(&m.stack[0], true)?;
            let child = inspect(&m.stack[1], false)?;
            ensure!(m.press_key(&|| true, key)? == Continue(()));
            ensure!(m.stack.len() == 1 && closes.get() == n);
            ensure!(m.stack[0].panel.layout.bounds(160) == location);
            ensure!(number(unsafe { root.accFocus() })? == 161);
            ensure!(unsafe { child.accDoDefaultAction(&1.into()) }.is_err());
        }
        unsafe { root.accDoDefaultAction(&161.into()) }.map_err(error)?;
        ensure!(pump(&mut m)? == Continue(()) && m.stack.len() == 2);
        let child = inspect(&m.stack[1], false)?;
        unsafe { child.accDoDefaultAction(&1.into()) }.map_err(error)?;
        ensure!(pump(&mut m)? == Break(Some(203)));
        drop(m);
        ensure!(unsafe { child.accDoDefaultAction(&1.into()) }.is_err());
        ensure!(unsafe { GetFocus() } == owner && unsafe { GetCapture() }.is_invalid());
        Ok(())
    })
}
