use super::*;
use crate::{model::metrics, ole::Host};
use windows::Win32::{
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::Input::KeyboardAndMouse::{GetCapture, GetFocus, IsWindowEnabled},
};

pub(super) fn local(w: HWND) -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(w, Some(&mut pid)) == GetCurrentThreadId()
            && pid == GetCurrentProcessId()
    }
}

fn hidden(w: HWND, class: &str) -> bool {
    let mut name = [0; 64];
    if !local(w) || unsafe { IsWindowVisible(w) }.as_bool() {
        return false;
    }
    let n = unsafe { GetClassNameW(w, &mut name) } as usize;
    name[..n].iter().copied().eq(class.encode_utf16())
}

pub(super) fn cache(owner: HWND, prior: Option<View>, current: View) -> AppResult<()> {
    let View {
        host,
        child,
        refresh,
        name,
        kind,
    } = current;
    verify!(hidden(host, "Static") && hidden(child, "SHELLDLL_DefView"));
    let flags = WINDOW_STYLE(unsafe { GetWindowLongW(host, GWL_STYLE) } as u32);
    verify!(flags.contains(WS_CHILD | WS_DISABLED) && !flags.contains(WS_VISIBLE));
    verify!(!unsafe { IsWindowEnabled(host) }.as_bool());
    verify!(
        unsafe { GetParent(host) }.ok() == Some(owner) && unsafe { IsChild(host, child) }.as_bool()
    );
    if let Some(old) = prior {
        verify!((old.host, old.child) == (host, child));
    }
    println!(
        r#"{{"integration":"view","hidden":true,"host_disabled":true,"cache_reused":{},"canonical_refresh":{refresh},"name_column":{name},"type_column":{kind}}}"#,
        prior.is_some()
    );
    verify!(refresh && name && kind);
    Ok(())
}

pub(super) fn destroyed(v: View) -> AppResult<()> {
    verify!(!unsafe { IsWindow(Some(v.host)).as_bool() || IsWindow(Some(v.child)).as_bool() });
    Ok(())
}

#[derive(Eq, PartialEq)]
pub(super) struct Snapshot {
    // Window-space icon origins, keyed by the same *file identity* before
    // and after the gesture. Never infer order from the enumeration alone.
    positions: Vec<[i32; 2]>,
    screens: [Vec<usize>; 2],
}

impl Snapshot {
    pub fn read(p: &Probe<'_>, layout: &Layout, items: &[Item]) -> AppResult<Self> {
        p.no_error()?;
        let owner = p.window.hwnd;
        verify!(local(owner) && unsafe { IsWindowVisible(owner) }.as_bool());
        verify!(unsafe { GetFocus() } == owner && unsafe { GetCapture() }.is_invalid());
        verify!(p.window.state.can_commit() && !p.window.controller.active());
        let state = p.window.state.borrow();
        verify!(state.items() == items && state.canvas.bounds == layout.bounds);
        let d = &state.desktop;
        verify!(!d.dragging() && d.selection().eq([1, 5]) && d.selection_anchor() == Some(5));
        let mut frames = d.frames();
        frames.sort_by_key(|f| f.id);
        verify!(frames.iter().map(|f| f.id).eq(0..items.len()));
        let mut screens = [Vec::new(), Vec::new()];
        let mut positions = Vec::new();
        for f in &frames {
            verify!(!f.ghost && f.focused == (f.id == 1) && f.selected == matches!(f.id, 1 | 5));
            let screen = usize::from((4..=6).contains(&f.id));
            let m = &layout.monitors[screen];
            let b = f.bounds;
            verify!(
                f.dpi == m.dpi
                    && b.left >= m.work.left
                    && b.top >= m.work.top
                    && b.right <= m.work.right
                    && b.bottom <= m.work.bottom
            );
            verify!(d.hit(center(f.icon)) == Some(f.id));
            verify!(f.lines.concat() == items[f.id].name);
            let pos = [f.icon.left, f.icon.top];
            verify!(!positions.contains(&pos));
            positions.push(pos);
            screens[screen].push(f.id);
        }
        for ids in &mut screens {
            ids.sort_by_key(|&id| positions[id]);
        }
        Ok(Self { positions, screens })
    }

    pub fn log(&self, case: &str) {
        println!(
            r#"{{"integration":"model","case":"{case}","items":{},"screens":{:?},"icon_xy":{:?},"selected":[1,5],"focus":1,"anchor":5,"hit":true,"focused_hwnd":true}}"#,
            self.positions.len(),
            self.screens,
            self.positions
        );
    }

    pub fn check(&self, earlier: &Self, action: Option<Action>, layout: &Layout) -> AppResult<()> {
        match action {
            None => verify!(self == earlier),
            Some(Action::Refresh) => {
                verify!(self.positions.len() == earlier.positions.len() + 1);
                verify!(self.positions.starts_with(&earlier.positions));
            }
            Some(sort @ (Action::ByName | Action::ByType)) => {
                let expected = order(sort, self.positions.len())?;
                verify!(
                    self.screens == expected && self.positions.len() == earlier.positions.len()
                );
                for (n, ids) in self.screens.iter().enumerate() {
                    verify!(ids != &earlier.screens[n]);
                    let monitor = &layout.monitors[n];
                    let m = metrics(monitor.dpi);
                    let x = monitor.work.left + (m.step_x - 1 - m.icon) / 2;
                    let y = monitor.work.top + (monitor.dpi as i32 * 2 + 72) / 144;
                    verify!(self.positions[ids[0]] == [x, y]);
                    for pair in ids.windows(2) {
                        let [l, t] = self.positions[pair[0]];
                        let next = self.positions[pair[1]];
                        verify!(
                            next == [l, t + m.step_y]
                                || (next == [l + m.step_x, y]
                                    && t + m.step_y + m.icon + m.font_px * 3 > monitor.work.bottom)
                        );
                    }
                }
            }
            _ => return Err("集成检查拒绝其他动作".into()),
        }
        Ok(())
    }
}

// Fixed expected paths for this deliberately non-sorted fixture. IDs 7+
// are R1.log to R5.log, each added only at the corresponding Refresh.
fn order(sort: Action, count: usize) -> AppResult<[Vec<usize>; 2]> {
    verify!((INITIAL..=NAMES.len()).contains(&count));
    let extra = INITIAL..count;
    let (first, last, other): (&[usize], &[usize], _) = match sort {
        Action::ByName => (&[1, 3, 2], &[0], vec![5, 6, 4]),
        Action::ByType => (&[2], &[3, 1, 0], vec![6, 5, 4]),
        _ => return Err("不是排列命令".into()),
    };
    let primary = first
        .iter()
        .copied()
        .chain(extra)
        .chain(last.iter().copied())
        .collect();
    Ok([primary, other])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn witness_orders_differ_on_both_monitors() {
        for count in INITIAL..=NAMES.len() {
            let names = order(Action::ByName, count).unwrap();
            let kinds = order(Action::ByType, count).unwrap();
            for screen in 0..2 {
                assert_ne!(names[screen], kinds[screen]);
                let sorted = |order: &[usize], by_type: bool| {
                    order.windows(2).all(|pair| {
                        let key =
                            |n: usize| (by_type.then(|| Path::new(NAMES[n]).extension()), NAMES[n]);
                        key(pair[0]) < key(pair[1])
                    })
                };
                assert!(sorted(&names[screen], false));
                assert!(sorted(&kinds[screen], true));
                assert_eq!(
                    names[screen].iter().collect::<BTreeSet<_>>(),
                    kinds[screen].iter().collect()
                );
            }
        }
    }
}
