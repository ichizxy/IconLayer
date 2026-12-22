//! Only the presentation index is returned in these scenarios. No index is
//! ever passed to a command provider. All input is local to the fixture STA.
#[cfg(test)]
pub(super) mod mixed;
#[cfg(test)]
mod stress;

use super::{
    Row, Style,
    input::{Session, screen},
    layout::Panel,
    paint::Skin,
    probe::{capture, ensure, inspect},
};
use crate::{
    AppResult,
    model::{Point, Rect},
    screens::{Layout, Monitor},
    shell::error,
};
use desktop_settings::Mode;
use std::{
    ops::ControlFlow::{Break, Continue},
    path::Path,
    time::{Duration, Instant},
};
use ui_core::popup::{Anchor, Hit, Scale};
use windows::Win32::{
    Foundation::*,
    System::Threading::*,
    UI::{
        Accessibility::SELFLAG_TAKEFOCUS, Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

fn item(label: &str, i: usize) -> Row {
    Row {
        label: label.into(),
        icon: "\u{e8a5}".into(),
        enabled: true,
        command: Some(i),
        ..Row::default()
    }
}

fn sample() -> Vec<Row> {
    let children = [
        "&TXT",
        "&Markdown",
        "&CSV",
        "&JSON",
        "&YAML",
        "&XML",
        "&LOG",
    ]
    .iter()
    .enumerate()
    .map(|(i, s)| item(s, 10 + i))
    .collect();
    let group = |label: &str, glyph: &str, children| Row {
        label: label.into(),
        icon: glyph.into(),
        enabled: true,
        children,
        ..Row::default()
    };
    vec![
        Row {
            icon: "\u{e72c}".into(),
            accelerator: "F5",
            ..item("刷新(&F)\tF5", 0)
        },
        Row {
            enabled: false,
            icon: "\u{e77f}".into(),
            ..item("粘贴(&P)\tCtrl+V", 1)
        },
        Row {
            checked: true,
            radio: true,
            icon: String::new(),
            ..item("按名称(&N)", 2)
        },
        Row::default(),
        group(
            "新建(&W)",
            "\u{e710}",
            vec![
                Row {
                    icon: "\u{e8b7}".into(),
                    ..item("文件夹(&F)", 3)
                },
                group("纯文本(&T)", "\u{e8a5}", children),
            ],
        ),
        Row {
            icon: "\u{e8a9}".into(),
            ..item("系统菜单(&S)", 4)
        },
    ]
}

fn center(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn corners(owner: HWND, rows: &[Row], dir: &Path, layout: &Layout) -> AppResult<()> {
    for (i, monitor) in layout.monitors.iter().enumerate() {
        let work = monitor.work;
        for (flip, x, y) in [
            (false, work.left + 2, work.top + 2),
            (true, work.right - 2, work.bottom - 2),
        ] {
            let mut m = Session::open(owner, POINT { x, y }, rows, Style(Mode::Custom))?;
            let key = |s: &mut Session, k| s.press_key(&|| true, k);
            ensure!(m.work == work && m.skin.scale.dpi == monitor.dpi);
            ensure!(key(&mut m, VK_HOME)? == Continue(()));
            ensure!(
                key(&mut m, VK_DOWN)? == Continue(())
                    && m.stack[0].panel.layout.selected == Some(2)
            );
            let reader = inspect(&m.stack[0], false)?;
            ensure!(
                key(&mut m, VK_DOWN)? == Continue(())
                    && m.stack[0].panel.layout.selected == Some(4)
            );
            for k in [VK_RIGHT, VK_DOWN, VK_RIGHT, VK_END, VK_UP] {
                ensure!(key(&mut m, k)? == Continue(()));
            }
            ensure!(m.stack.len() == 3 && m.stack[2].panel.layout.selected == Some(5));
            for (level, popup) in m.stack.iter().enumerate() {
                let r = popup.panel.layout.area;
                ensure!(
                    r.left >= work.left
                        && r.right <= work.right
                        && r.top >= work.top
                        && r.bottom <= work.bottom
                );
                ensure!(level == 0 || popup.panel.layout.leftward == flip);
                inspect(popup, level < 2)?;
            }
            let side = if flip { "right" } else { "left" };
            capture(&m, &dir.join(format!("corner-{i}-{side}.png")))?;
            ensure!(key(&mut m, VK_ESCAPE)? == Continue(()) && m.stack.len() == 2);
            inspect(&m.stack[1], false)?;
            ensure!(key(&mut m, VK_LEFT)? == Continue(()) && m.stack.len() == 1);
            inspect(&m.stack[0], false)?;
            ensure!(key(&mut m, VK_ESCAPE)? == Break(None));
            drop(m);
            ensure!(unsafe { reader.accChildCount() }.is_err());
            ensure!(unsafe { GetFocus() } == owner && unsafe { GetCapture() }.is_invalid());
            println!(
                r#"{{"check":"popup_edge","scope":"physical","monitor":{i},"dpi":{},"work":[{},{},{},{}],"side":"{side}","levels":3,"msaa_disconnect":true,"commands":0,"status":"pass"}}"#,
                monitor.dpi, work.left, work.top, work.right, work.bottom
            );
        }
    }
    if layout.monitors.len() < 2 {
        println!(
            r#"{{"check":"popup_edge","scope":"physical","monitor":1,"status":"unavailable"}}"#
        );
        return Err("未检测到副屏，无法验证第二台物理显示器的菜单边缘".into());
    }
    Ok(())
}

fn settle(menu: &mut Session, levels: usize) -> AppResult<()> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while menu.stack.len() != levels {
        ensure!(Instant::now() < deadline && menu.step(&|| true)?.1 == Continue(()));
    }
    Ok(())
}

fn diagonal(owner: HWND, at: POINT, rows: &[Row], flip: bool, dir: &Path) -> AppResult<()> {
    let mut m = Session::open(owner, at, rows, Style(Mode::Custom))?;
    let start = center(m.stack[0].panel.layout.item(4));
    ensure!(m.pointer(0, WM_MOUSEMOVE, start)? == Continue(()));
    settle(&mut m, 2)?;
    let child = m.stack[1].hwnd;
    let area = m.stack[1].panel.layout.area;
    ensure!(m.stack[1].panel.layout.leftward == flip);
    let edge = if flip { area.right } else { area.left };
    let length = (edge - start.x).abs();
    let mut crossed = 0;
    for step in 1..length - 1 {
        let point = Point {
            x: start.x + step * (edge - start.x).signum(),
            y: start.y + (step * (area.bottom - 3 - start.y) + length / 2) / length,
        };
        if flip && point.y >= m.stack[0].panel.layout.item(5).bottom {
            break;
        }
        ensure!(m.pointer(0, WM_MOUSEMOVE, point)? == Continue(()));
        if m.stack[0].panel.layout.hit(point) == Hit::Item(5) {
            crossed += 1;
            // More than 350 ms in the sibling while still making progress.
            if crossed % 10 == 0 {
                let until = Instant::now() + Duration::from_millis(70);
                while Instant::now() < until {
                    ensure!(m.step(&|| true)?.1 == Continue(()));
                }
            }
        }
        ensure!(
            m.stack.len() == 2
                && m.stack[1].hwnd == child
                && m.stack[0].panel.layout.selected == Some(4)
        );
    }
    ensure!(crossed > 0);
    if flip {
        // Once motion stops the neighboring row must become usable.
        settle(&mut m, 1)?;
        ensure!(m.stack[0].panel.layout.selected == Some(5));
        ensure!(m.press_key(&|| true, VK_ESCAPE)? == Break(None));
        return Ok(());
    }
    let plain = center(m.stack[1].panel.layout.item(1));
    ensure!(m.pointer(1, WM_MOUSEMOVE, plain)? == Continue(()));
    settle(&mut m, 3)?;
    let markdown = center(m.stack[2].panel.layout.item(1));
    ensure!(m.pointer(2, WM_MOUSEMOVE, markdown)? == Continue(()));
    ensure!(m.stack[2].panel.layout.selected == Some(1));
    capture(&m, &dir.join("hover-third.png"))?;
    ensure!(m.pointer(2, WM_LBUTTONDOWN, markdown)? == Continue(()));
    ensure!(m.pointer(2, WM_LBUTTONUP, markdown)? == Break(Some(11)));
    Ok(())
}

fn pointer(owner: HWND, at: POINT, rows: &[Row], dir: &Path) -> AppResult<()> {
    diagonal(owner, at, rows, false, dir)?;
    let right = Layout::physical()?.monitors[0].work.right;
    diagonal(
        owner,
        POINT {
            x: right - 2,
            y: at.y,
        },
        rows,
        true,
        dir,
    )?;
    let mut m = Session::open(owner, at, rows, Style(Mode::Builtin))?;
    let disabled = center(m.stack[0].panel.layout.item(1));
    ensure!(m.pointer(0, WM_LBUTTONDOWN, disabled)? == Continue(()));
    ensure!(m.pointer(0, WM_LBUTTONUP, disabled)? == Continue(()));
    ensure!(m.press_key(&|| true, VK_P)? == Continue(()));
    ensure!(m.stack[0].panel.layout.selected.is_none());
    for k in [VK_W, VK_T] {
        ensure!(m.press_key(&|| true, k)? == Continue(()));
    }
    ensure!(m.press_key(&|| true, VK_M)? == Break(Some(11)));
    drop(m);
    let mut m = Session::open(owner, at, rows, Style(Mode::Custom))?;
    ensure!(m.press_key(&|| true, VK_F5)? == Break(Some(0)));
    drop(m);
    let mut m = Session::open(owner, at, rows, Style(Mode::Custom))?;
    let reader = inspect(&m.stack[0], false)?;
    unsafe {
        ensure!(reader.accDoDefaultAction(&2.into()).is_err());
        reader
            .accSelect(SELFLAG_TAKEFOCUS as i32, &3.into())
            .map_err(error)?;
        reader.accDoDefaultAction(&5.into()).map_err(error)?;
    }
    settle(&mut m, 2)?;
    inspect(&m.stack[0], true)?;
    ensure!(m.press_key(&|| true, VK_ESCAPE)? == Continue(()));
    ensure!(m.press_key(&|| true, VK_ESCAPE)? == Break(None));
    drop(m);
    ensure!(unsafe { reader.accDoDefaultAction(&1.into()) }.is_err());
    println!(
        r#"{{"check":"popup_input","scope":"owned_hwnd","hover":true,"diagonal":true,"disabled":true,"mnemonic":true,"shortcut":true,"msaa_action":true,"commands":0,"status":"pass"}}"#
    );
    Ok(())
}

// Real second -> third panel crossing. The fixture adds inert sibling rows
// so both edges of a separator are covered even without Office templates.
fn cascade(owner: HWND, work: Rect, rows: &[Row]) -> AppResult<()> {
    let mut samples = 0;
    for up in [false, true] {
        let mut rows = rows.to_vec();
        let second = &mut rows[4].children;
        second.extend([
            Row::default(),
            item("模板 A", 20),
            item("模板 B", 21),
            item("模板 C", 22),
        ]);
        if up {
            second.reverse();
        }
        let active = if up { 4 } else { 1 };
        let index = if up { 0 } else { 6 };
        for flip in [false, true] {
            for adjust in [false, true] {
                let at = POINT {
                    x: if flip { work.right - 2 } else { work.left + 2 },
                    y: if up { work.bottom - 2 } else { work.top + 2 },
                };
                let mut m = Session::open(owner, at, &rows, Style(Mode::Custom))?;
                ensure!(m.press_key(&|| true, VK_W)? == Continue(()) && m.stack.len() == 2);
                let row = m.stack[1].panel.layout.item(active);
                let separator = m.stack[1].panel.layout.item(if up { 3 } else { 2 });
                let offset = if adjust { m.skin.scale.px(5) } else { 2 };
                let start = Point {
                    x: center(row).x,
                    y: if up {
                        row.top + offset
                    } else {
                        row.bottom - offset
                    },
                };
                ensure!(
                    m.pointer(1, WM_MOUSEMOVE, if adjust { center(row) } else { start })?
                        == Continue(())
                );
                settle(&mut m, 3)?;
                if adjust {
                    ensure!(m.pointer(1, WM_MOUSEMOVE, start)? == Continue(()));
                }
                let hwnd = m.stack[2].hwnd;
                ensure!(m.stack[2].panel.layout.leftward == flip);
                let target = m.stack[2].panel.layout.item(index);
                let edge = if flip { target.right - 1 } else { target.left };
                let dx = (edge - start.x).abs() + if adjust { m.skin.scale.px(39) } else { 0 };
                let dy = (center(target).y - start.y).abs();
                let steps = dx.max(dy);
                let mut gap = false;
                let mut seen = [false; 2];
                for step in 1..=steps {
                    let shift = |total| (total * step + steps / 2) / steps;
                    let p = Point {
                        x: start.x + if flip { -shift(dx) } else { shift(dx) },
                        y: start.y + if up { -shift(dy) } else { shift(dy) },
                    };
                    if m.stack[2].panel.layout.area.contains(p) {
                        ensure!(m.pointer(2, WM_MOUSEMOVE, p)? == Continue(()));
                    } else if m.stack[1].panel.layout.area.contains(p) {
                        seen[0] |= p.y == separator.top;
                        seen[1] |= p.y == separator.bottom - 1;
                        ensure!(m.pointer(1, WM_MOUSEMOVE, p)? == Continue(()));
                    } else if !gap {
                        gap = true;
                        let parent = m.stack[1].hwnd;
                        ensure!(m.post(&|| true, parent, WM_MOUSELEAVE, 0, 0)? == Continue(()));
                    }
                    ensure!(
                        m.stack.len() == 3
                            && m.stack[2].hwnd == hwnd
                            && m.stack[1].panel.layout.selected == Some(active)
                    );
                    samples += 1;
                }
                ensure!(seen == [true, true] && m.stack[2].panel.layout.selected == Some(index));
                let p = center(target);
                ensure!(m.pointer(2, WM_LBUTTONDOWN, p)? == Continue(()));
                ensure!(m.pointer(2, WM_LBUTTONUP, p)? == Break(Some(10 + index)));
            }
        }
    }
    println!(
        r#"{{"check":"popup_cascade","scope":"owned_hwnd","from":2,"to":3,"paths":8,"samples":{samples},"separator_edges":true,"up_down":true,"left_right":true,"reposition":true,"commands":0,"status":"pass"}}"#
    );
    Ok(())
}

fn keyboard(owner: HWND, at: POINT, rows: &[Row]) -> AppResult<()> {
    let post = |m: &mut Session, message, key: VIRTUAL_KEY, flags: isize| {
        let hwnd = m.stack.last().unwrap().hwnd;
        // WM_SYSKEYDOWN carries Alt in bit 29; exercise that path without
        // relying on a latched modifier in the thread's keyboard state.
        super::probe::with_keys(&[], || {
            m.post(&|| true, hwnd, message, key.0 as usize, flags | 1)
        })
    };
    let repeat = 1 << 30;
    let alt = 1 << 29;
    let labels = [
        item("删除\tF5", 27),
        item("刷新\tDel", 63),
        item("错误提示\tEnter", 11),
    ];
    let mut m = Session::open(owner, at, &labels, Style(Mode::Builtin))?;
    for key in [VK_F5, VK_DELETE, VK_RETURN] {
        ensure!(m.press_key(&|| true, key)? == Continue(()));
    }
    ensure!(m.press_key(&|| true, VK_ESCAPE)? == Break(None));
    drop(m);
    let mut defaults = [
        item("其他", 4),
        Row {
            accelerator: "Enter",
            ..item("打开\tEnter", 7)
        },
    ];
    let mut m = Session::open(owner, at, &defaults, Style(Mode::Custom))?;
    ensure!(post(&mut m, WM_KEYDOWN, VK_RETURN, repeat)? == Continue(()));
    ensure!(m.press_key(&|| true, VK_RETURN)? == Break(Some(7)));
    drop(m);
    let mut m = Session::open(owner, at, &defaults, Style(Mode::Builtin))?;
    ensure!(m.press_key(&|| true, VK_HOME)? == Continue(()));
    ensure!(m.press_key(&|| true, VK_RETURN)? == Break(Some(4)));
    drop(m);
    defaults[1].enabled = false;
    let mut m = Session::open(owner, at, &defaults, Style(Mode::Custom))?;
    ensure!(m.press_key(&|| true, VK_RETURN)? == Continue(()));
    ensure!(m.press_key(&|| true, VK_ESCAPE)? == Break(None));
    drop(m);
    let mut m = Session::open(owner, at, rows, Style(Mode::Custom))?;
    ensure!(m.press_key(&|| true, VK_W)? == Continue(()));
    ensure!(m.press_key(&|| true, VK_T)? == Continue(()));
    ensure!(m.stack.len() == 3 && m.stack[2].panel.layout.selected == Some(0));
    for (msg, key, flags) in [
        (WM_KEYDOWN, VK_T, repeat),
        (WM_CHAR, VK_T, repeat),
        (WM_SYSKEYDOWN, VK_SPACE, alt),
        (WM_SYSKEYDOWN, VK_RETURN, alt),
        (WM_KEYDOWN, VK_ESCAPE, repeat),
    ] {
        ensure!(post(&mut m, msg, key, flags)? == Continue(()));
        ensure!(m.stack.len() == 3 && m.stack[2].panel.layout.selected == Some(0));
    }
    ensure!(post(&mut m, WM_KEYDOWN, VK_DOWN, repeat)? == Continue(()));
    ensure!(m.stack[2].panel.layout.selected == Some(1));
    for key in [VK_ESCAPE, VK_ESCAPE, VK_RETURN] {
        ensure!(m.press_key(&|| true, key)? == Continue(()));
    }
    ensure!(m.stack.len() == 2 && m.stack[1].panel.layout.selected == Some(0));
    ensure!(post(&mut m, WM_KEYDOWN, VK_RETURN, repeat)? == Continue(()));
    ensure!(m.press_key(&|| true, VK_RETURN)? == Break(Some(3)));
    println!(
        r#"{{"check":"popup_keyboard","scope":"owned_hwnd","unbound_label_ignored":true,"trusted_default":true,"disabled_default_blocked":true,"highlight_overrides_default":true,"repeat_navigation":true,"repeat_activation_blocked":true,"system_space_blocked":true,"commands":0,"status":"pass"}}"#
    );
    Ok(())
}

fn scrolling(owner: HWND, at: POINT, dir: &Path) -> AppResult<()> {
    let rows: Vec<_> = (0..160).map(|i| item(&format!("文本 {i:03}"), i)).collect();
    let mut m = Session::open(owner, at, &rows, Style(Mode::Builtin))?;
    let p = center(m.stack[0].panel.layout.area);
    let position = ((p.x as u16 as u32) | ((p.y as u16 as u32) << 16)) as isize;
    let hwnd = m.stack[0].hwnd;
    ensure!(
        m.post(
            &|| true,
            hwnd,
            WM_MOUSEWHEEL,
            (-120i16 as u16 as usize) << 16,
            position
        )? == Continue(())
    );
    ensure!(m.stack[0].panel.layout.bounds(0).is_none());
    for key in [VK_HOME, VK_NEXT, VK_PRIOR, VK_END] {
        ensure!(m.press_key(&|| true, key)? == Continue(()));
    }
    let panel = &m.stack[0].panel;
    ensure!(
        panel.layout.selected == Some(159)
            && panel.layout.bounds(159) == Some(panel.layout.item(159))
    );
    capture(&m, &dir.join("scroll-end.png"))?;
    ensure!(m.press_key(&|| true, VK_RETURN)? == Break(Some(159)));
    println!(
        r#"{{"check":"popup_scroll","scope":"owned_hwnd","rows":160,"wheel":true,"keyboard":true,"commands":0,"status":"pass"}}"#
    );
    Ok(())
}

fn dynamic(owner: HWND, at: POINT, dir: &Path) -> AppResult<()> {
    use crate::pixels::Dib;
    use std::cell::Cell;
    let mut icon = Dib::new(16, 16)?;
    for (i, p) in icon.pixels().iter_mut().enumerate() {
        let (x, y) = (i % 16, i / 16);
        *p = match (x, y) {
            (1..=7, 3..=4) | (1..=14, 5..=6) => 0xffc78316,
            (1..=14, 7..=12) => 0xffffbe37,
            _ => 0,
        };
    }
    let lazy = |label: &str, id| Row {
        label: label.into(),
        enabled: true,
        lazy: Some(id),
        ..Row::default()
    };
    let rows = [
        Row {
            bitmap: icon.unselect(),
            default_item: true,
            accelerator: "Enter",
            ..item("打开(&O)\tEnter", 1)
        },
        lazy("打开方式(&H)", 7),
        lazy("发送到(&N)", 8),
        Row::default(),
        Row {
            enabled: false,
            icon: "\u{e77f}".into(),
            ..item("粘贴(&P)\tCtrl+V", 2)
        },
        Row {
            icon: "\u{e8c8}".into(),
            ..item("复制(&C)\tCtrl+C", 3)
        },
        Row::default(),
        Row {
            label: "桌面管理(&M)".into(),
            icon: "\u{e7f4}".into(),
            enabled: true,
            children: vec![item("设置", 4)],
            ..Row::default()
        },
    ];
    for style in Style::painted() {
        let name = style.0.id();
        let calls = Cell::new(0);
        let first_send = Cell::new(true);
        let load = |id| {
            calls.set(calls.get() + 1);
            Ok(match id {
                7 => vec![
                    Row {
                        checked: true,
                        bitmap: rows[0].bitmap,
                        ..item("默认应用(&D)\tCtrl+D", 10)
                    },
                    lazy("其他应用(&T)", 9),
                ],
                8 if first_send.replace(false) => vec![],
                8 => vec![item("目标目录", 12)],
                9 => vec![item("A && B(&B)", 11)],
                _ => return Err("意外加载菜单".into()),
            })
        };
        let closed = std::cell::RefCell::new(Vec::new());
        let close = |key| {
            closed.borrow_mut().push(key);
            Ok(())
        };
        let mut m = Session::open(owner, at, &rows, style)?
            .with_loader(&load)
            .with_close(&close);
        let point = center(m.stack[0].panel.layout.item(1));
        ensure!(m.pointer(0, WM_MOUSEMOVE, point)? == Continue(()));
        ensure!(calls.get() == 0);
        capture(&m, &dir.join(format!("lazy-{name}.png")))?;
        settle(&mut m, 2)?;
        inspect(&m.stack[0], true)?;
        ensure!(calls.get() == 1);
        for key in [VK_LEFT, VK_RIGHT, VK_DOWN] {
            ensure!(m.press_key(&|| true, key)? == Continue(()));
        }
        ensure!(calls.get() == 2 && m.stack[1].panel.layout.selected == Some(1));
        capture(&m, &dir.join(format!("lazy-{name}.2.png")))?;
        let point = center(m.stack[1].panel.layout.item(1));
        for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
            ensure!(m.pointer(1, msg, point)? == Continue(()));
        }
        ensure!(calls.get() == 3 && m.stack.len() == 3);
        ensure!(*closed.borrow() == [7]);
        inspect(&m.stack[1], true)?;
        inspect(&m.stack[2], false)?;
        for key in [VK_ESCAPE, VK_ESCAPE] {
            ensure!(m.press_key(&|| true, key)? == Continue(()));
        }
        let mut send = center(m.stack[0].panel.layout.item(2));
        for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
            ensure!(m.pointer(0, msg, send)? == Continue(()));
        }
        send.x += 1;
        ensure!(m.pointer(0, WM_MOUSEMOVE, send)? == Continue(()));
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            ensure!(m.step(&|| true)?.1 == Continue(()));
        }
        ensure!(calls.get() == 4 && m.stack.len() == 1);
        ensure!(*closed.borrow() == [7, 9, 7, 8]);
        ensure!(m.stack[0].panel.rows[2].enabled());
        ensure!(m.stack[0].panel.layout.selected == Some(2));
        let reader = inspect(&m.stack[0], false)?;
        ensure!(m.press_key(&|| true, VK_N)? == Continue(()));
        ensure!(calls.get() == 5 && m.stack.len() == 2);
        ensure!(m.stack[1].panel.rows[0].command == Some(12));
        inspect(&m.stack[1], false)?;
        ensure!(m.press_key(&|| true, VK_ESCAPE)? == Continue(()));
        ensure!(m.stack[0].panel.layout.selected == Some(2));
        unsafe { reader.accDoDefaultAction(&2.into()) }.map_err(error)?;
        settle(&mut m, 2)?;
        ensure!(m.press_key(&|| true, VK_T)? == Continue(()));
        ensure!(m.press_key(&|| true, VK_B)? == Break(Some(11)));
        ensure!(calls.get() == 7);
        ensure!(*closed.borrow() == [7, 9, 7, 8, 8]);
    }
    let mut m = Session::open(owner, at, &rows, Style(Mode::Custom))?
        .with_loader(&|_| Err("加载菜单失败".into()));
    ensure!(m.press_key(&|| true, VK_H) == Err("加载菜单失败".into()));
    drop(m);
    let valid = Cell::new(true);
    let invalidate = |_| {
        valid.set(false);
        Ok(vec![item("已失效", 99)])
    };
    let mut m = Session::open(owner, at, &rows, Style(Mode::Builtin))?.with_loader(&invalidate);
    ensure!(m.press_key(&|| valid.get(), VK_H)? == Break(None));
    ensure!(m.stack.len() == 1 && !valid.get());
    let styles = Style::painted().count();
    println!(
        r#"{{"check":"popup_lazy","scope":"owned_hwnd","depth":3,"styles":{styles},"hover":true,"msaa_action":true,"empty_retry":true,"cached":false,"reloaded":true,"stale_cancel":true,"commands":0,"status":"pass"}}"#
    );
    Ok(())
}

fn cancelled(owner: HWND, at: POINT, rows: &[Row]) -> AppResult<()> {
    let open = || Session::open(owner, at, rows, Style(Mode::Custom));
    let mut m = open()?;
    let outside = LPARAM(32 | (48 << 16));
    unsafe { PostMessageW(Some(owner), WM_LBUTTONDOWN, WPARAM(1), outside) }.map_err(error)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while m.step(&|| true)?.1 == Continue(()) {
        ensure!(Instant::now() < deadline);
    }
    drop(m);
    let mut msg = MSG::default();
    ensure!(
        unsafe {
            PeekMessageW(
                &mut msg,
                Some(owner),
                WM_LBUTTONDOWN,
                WM_LBUTTONDOWN,
                PM_REMOVE,
            )
        }
        .as_bool()
    );
    ensure!(msg.hwnd == owner && msg.lParam == outside && msg.wParam == WPARAM(1));
    let mut m = open()?;
    unsafe {
        let _ = SetFocus(None);
    }
    ensure!(m.step(&|| true)?.1 == Break(None));
    drop(m);
    ensure!(unsafe { GetFocus() }.is_invalid());
    unsafe {
        let _ = SetFocus(Some(owner));
    }
    ensure!(unsafe { GetFocus() } == owner);
    let mut m = open()?;
    ensure!(m.press_key(&|| true, VK_HOME)? == Continue(()));
    ensure!(m.press_key(&|| false, VK_RETURN)? == Break(None));
    drop(m);
    for msg in [WM_CANCELMODE, WM_DISPLAYCHANGE, WM_DPICHANGED] {
        let mut m = open()?;
        unsafe {
            SendMessageW(m.stack[0].hwnd, msg, None, None);
        }
        ensure!(m.step(&|| true)?.1 == Break(None));
    }
    println!(
        r#"{{"check":"popup_cancel","scope":"owned_hwnd","outside_queue":true,"lost_focus":true,"invalid_session":true,"simulated_topology":true,"commands":0,"status":"pass"}}"#
    );
    Ok(())
}

fn resources(owner: HWND, at: POINT, rows: &[Row]) -> AppResult<()> {
    let counts = || unsafe {
        (
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
        )
    };
    let (gdi, user) = counts();
    for _ in 0..24 {
        let mut m = Session::open(owner, at, rows, Style(Mode::Custom))?;
        let hwnd = m.stack[0].hwnd;
        ensure!(m.press_key(&|| true, VK_ESCAPE)? == Break(None));
        drop(m);
        ensure!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        ensure!(unsafe { GetCapture() }.is_invalid() && unsafe { GetFocus() } == owner);
    }
    let (after_gdi, after_user) = counts();
    let balanced = gdi > 0 && user > 0 && after_gdi <= gdi && after_user <= user;
    let status = if balanced { "pass" } else { "fail" };
    println!(
        r#"{{"check":"popup_resources","scope":"process","opens":24,"gdi":[{gdi},{after_gdi}],"user":[{user},{after_user}],"commands":0,"status":"{status}"}}"#
    );
    ensure!(balanced);
    Ok(())
}

fn simulated(rows: &[Row]) -> AppResult<()> {
    let mut cases = 0;
    for style in Style::painted() {
        let dpis = [96, 120, 144, 168, 192];
        for first in 0..dpis.len() {
            let layout = Layout {
                bounds: Rect {
                    left: -1920,
                    top: -2160,
                    right: 3840,
                    bottom: 1440,
                },
                monitors: [
                    (-1920, -110, 1920, 1080),
                    (0, 0, 2560, 1440),
                    (0, -2160, 3840, 2160),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (left, top, w, h))| Monitor {
                    id: i.to_string(),
                    dpi: dpis[(first + i) % dpis.len()],
                    work: Rect {
                        left,
                        top,
                        right: left + w,
                        bottom: top + h - 40,
                    },
                })
                .collect(),
            };
            for monitor in &layout.monitors {
                let work = monitor.work;
                for (x, y) in [(work.left, work.top), (work.right - 1, work.bottom - 1)] {
                    let selected = screen(&layout, POINT { x, y })?;
                    ensure!(selected == monitor);
                    let scale = Scale { dpi: selected.dpi };
                    let skin = Skin::new(scale, style, false, true)?;
                    let mut anchor = Anchor::Root(Point { x, y });
                    let mut list = rows;
                    for i in [4, 1, 6] {
                        let mut p =
                            Panel::new(list, scale, work, anchor, skin.width(list)?)?.layout;
                        p.select(Some(i));
                        let r = p.area;
                        ensure!(
                            r.left >= work.left
                                && r.top >= work.top
                                && r.right <= work.right
                                && r.bottom <= work.bottom
                        );
                        ensure!(p.hit(center(p.item(i))) == Hit::Item(i));
                        ensure!(
                            matches!(anchor, Anchor::Root(_))
                                || p.leftward == (x == work.right - 1)
                        );
                        anchor = p.child_anchor(i);
                        list = &list[i].children;
                    }
                    cases += 1;
                }
            }
        }
    }
    println!(
        r#"{{"check":"popup_scale","scope":"simulated","dpi":[96,120,144,168,192],"widths":[1920,2560,3840],"negative_xy":true,"cases":{cases},"status":"pass"}}"#
    );
    Ok(())
}

pub(super) fn run(owner: HWND, dir: &Path) -> AppResult<()> {
    let rows = sample();
    let layout = Layout::physical()?;
    let monitor = &layout.monitors[0];
    let at = POINT {
        x: monitor.work.left + 100,
        y: monitor.work.top + 100,
    };
    simulated(&rows)?;
    corners(owner, &rows, dir, &layout)?;
    pointer(owner, at, &rows, dir)?;
    cascade(owner, monitor.work, &rows)?;
    keyboard(owner, at, &rows)?;
    scrolling(owner, at, dir)?;
    dynamic(owner, at, dir)?;
    for (high, composed, name) in [(true, true, "contrast"), (false, false, "no-dwm")] {
        let skin = Skin::new(
            Scale { dpi: monitor.dpi },
            Style(Mode::Custom),
            high,
            composed,
        )?;
        let mut m = Session::create(owner, at, &rows, skin, monitor.work)?;
        ensure!(m.stack[0].alpha.is_none());
        ensure!(m.press_key(&|| true, VK_HOME)? == Continue(()));
        capture(&m, &dir.join(format!("simulated-{name}.png")))?;
        ensure!(m.press_key(&|| true, VK_ESCAPE)? == Break(None));
    }
    cancelled(owner, at, &rows)?;
    resources(owner, at, &rows)
}

#[test]
#[ignore = "captures generated menus and checks process handle counts; run alone"]
fn private_menu_themes() -> AppResult<()> {
    use crate::settings::{self, Preferences};
    crate::fixture::project_target()?;
    settings::private_session(|owner| {
        let dir = crate::fixture::fresh_dir("menu-themes")?;
        println!("private_menu_themes_dir={}", dir.display());
        unsafe {
            let _ = ShowWindow(owner, SW_SHOWNORMAL);
            if !IsWindowVisible(owner).as_bool() {
                let _ = ShowWindow(owner, SW_SHOWNORMAL);
            }
            let _ = SetFocus(Some(owner));
        }
        ensure!(crate::session::isolated() && unsafe { GetFocus() } == owner);
        let layout = Layout::physical()?;
        let m = layout
            .monitors
            .iter()
            .min_by_key(|m| m.dpi.abs_diff(144))
            .ok_or("缺少显示器")?;
        let at = POINT {
            x: m.work.left + 50,
            y: m.work.top + 50,
        };
        let rows = sample();
        simulated(&rows)?;
        let scale = Scale { dpi: m.dpi };
        let compact = Rect {
            right: at.x + scale.px(208),
            bottom: at.y + scale.px(150),
            left: at.x,
            top: at.y,
        };
        let mut crowded = rows.clone();
        crowded.push(Row {
            checked: true,
            default_item: true,
            ..item("显示所有文件扩展名(&E)\tCtrl+Shift+E", 5)
        });
        {
            let skin = Skin::new(scale, Style(Mode::Custom), false, false)?;
            let mut menu = Session::create(owner, at, &crowded, skin, compact)?;
            ensure!(menu.press_key(&|| true, VK_END)? == Continue(()));
            let page = &menu.stack[0].panel.layout;
            ensure!(page.selected == Some(6) && page.bounds(6) == Some(page.item(6)));
            capture(&menu, &dir.join("compact.png"))?;
        }
        let prefs = settings::Session::fixture(dir.clone());
        for mode in Mode::ALL {
            let name = mode.id();
            prefs.commit(Preferences {
                mode,
                ..Default::default()
            })?;
            let reopened = settings::Session::fixture(dir.clone());
            ensure!(reopened.mode() == mode);
            let Some(style) = Style::for_mode(reopened.mode()) else {
                ensure!(mode.design().menu_face(false).is_none());
                continue;
            };
            let face = style.face();
            ensure!(face.colors.design == mode.design());
            let mut menu = Session::open(owner, at, &rows, style)?;
            ensure!(menu.skin.radius == menu.skin.scale.px(face.radius));
            for key in [VK_HOME, VK_DOWN, VK_DOWN] {
                ensure!(menu.press_key(&|| true, key)? == Continue(()));
            }
            ensure!(menu.stack[0].panel.layout.selected == Some(4));
            inspect(&menu.stack[0], false)?;
            capture(&menu, &dir.join(format!("{name}.png")))?;
            ensure!(menu.press_key(&|| true, VK_RIGHT)? == Continue(()));
            inspect(&menu.stack[0], true)?;
            inspect(&menu.stack[1], false)?;
            capture(&menu, &dir.join(format!("{name}-child.png")))?;
            ensure!(menu.press_key(&|| true, VK_RETURN)? == Break(Some(3)));
        }
        for (high, name) in [(true, "contrast"), (false, "no-dwm")] {
            let skin = Skin::new(Scale { dpi: m.dpi }, Style(Mode::Custom), high, high)?;
            ensure!((skin.radius == 0) == high);
            ensure!(skin.alpha.is_none());
            let mut menu = Session::create(owner, at, &rows, skin, m.work)?;
            ensure!(menu.press_key(&|| true, VK_HOME)? == Continue(()));
            capture(&menu, &dir.join(format!("{name}.png")))?;
        }
        dynamic(owner, at, &dir)?;
        scrolling(owner, at, &dir)?;
        resources(owner, at, &rows)
    })
}

#[test]
#[ignore = "generated menus on a private non-input desktop, requires two monitors"]
fn private_presenter() -> AppResult<()> {
    use windows::{
        Win32::{
            System::Com::CoCreateGuid,
            UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        },
        core::w,
    };
    crate::fixture::project_target()?;
    crate::check::menus::private(|| {
        ensure!(crate::session::isolated());
        let out = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name(format!(
                "presenter-{:?}",
                unsafe { CoCreateGuid() }.map_err(error)?
            ));
        std::fs::create_dir(&out).map_err(|e| e.to_string())?;
        println!("private_presenter_dir={}", out.display());
        let owner = unsafe {
            // This isolated STA otherwise sees a virtual 96 DPI desktop.
            ensure!(
                !SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
                    .is_invalid()
            );
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                20,
                20,
                200,
                200,
                None,
                None,
                None,
                None,
            )
            .map_err(error)?;
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            if !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            }
            let _ = SetFocus(Some(hwnd));
            hwnd
        };
        let result = run(owner, &out);
        unsafe { DestroyWindow(owner) }.map_err(error)?;
        result
    })
}
