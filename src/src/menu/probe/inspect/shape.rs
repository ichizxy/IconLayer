//! Observation never captures pixels or chooses a command. Bind an observed #32768
//! to its *current* HMENU, not the handle/positions passed to TrackPopupMenu.
//! If an extension replaces the menu and the association is lost, stop.
use super::*;

pub(super) fn active(owner: HWND) -> bool {
    let mut g = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as _,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut g).is_ok() && g.hwndMenuOwner == owner }
}

pub(super) fn handle(hwnd: HWND) -> Option<HMENU> {
    let mut info = MENUBARINFO {
        cbSize: size_of::<MENUBARINFO>() as _,
        ..Default::default()
    };
    unsafe {
        if GetMenuBarInfo(hwnd, OBJID_CLIENT, 0, &mut info).is_err()
            || info.hMenu.is_invalid()
            || !IsMenu(info.hMenu).as_bool()
        {
            return None;
        }
        Some(info.hMenu)
    }
}

fn summary(
    test: &Test,
    name: &str,
    level: &str,
    menu: HMENU,
    hwnd: Option<HWND>,
    same: bool,
) -> AppResult<()> {
    println!(
        "{}",
        snapshot(name, level, menu, hwnd, same, same.then_some(test))?
    );
    Ok(())
}

pub(super) fn snapshot(
    name: &str,
    level: &str,
    menu: HMENU,
    hwnd: Option<HWND>,
    same: bool,
    app: Option<&Test>,
) -> AppResult<String> {
    let count = unsafe { GetMenuItemCount(Some(menu)) };
    if !(1..=4096).contains(&count) {
        return Err("无可核验的菜单结构".into());
    }
    let mut rect = RECT::default();
    let (mut style, mut ex_style) = (0, 0);
    if let Some(hwnd) = hwnd {
        unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(error)?;
        style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    }
    let (range, shared) = body(app, menu, count)?;
    let mut rows = Vec::new();
    let mut owner_draw = 0;
    let mut unknown = 0;
    for i in range {
        let row = item(menu, i)?;
        owner_draw += usize::from(row.owner_draw);
        unknown += usize::from(row.label == "other");
        rows.push(format!(
            "\"{}{}{}\"",
            row.label,
            if row.submenu { ">" } else { "" },
            if row.disabled && row.label != "separator" {
                "!"
            } else {
                ""
            }
        ));
    }
    let items = rows.join(",");
    let excluded = count - rows.len() as i32 - shared;
    let boundary = if app.is_some() {
        format!(r#","shared_shell_separators":{shared}"#)
    } else {
        String::new()
    };
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    Ok(format!(
        r#"{{"case":"{name}","level":"{level}","same_as_requested_handle":{same},"size":[{w},{h}],"style":{style},"ex_style":{ex_style},"items":[{items}],"owner_draw":{owner_draw},"unknown":{unknown},"excluded_app_rows":{excluded}{boundary},"commands":0}}"#
    ))
}

pub(super) fn hilite(menu: HMENU, index: u32) -> bool {
    let mut m = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_STATE,
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, index, true, &mut m).is_ok() && m.fState.contains(MFS_HILITE) }
}

impl Test {
    pub(in crate::menu::probe) fn initial(&self) -> AppResult<()> {
        let case = self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("缺少案例名")?;
        summary(self, case, "request", self.root.get(), None, true)
    }

    pub(in crate::menu::probe) fn observe_shape(
        &self,
        visible: &[HWND],
        new_items: bool,
    ) -> AppResult<()> {
        let case = self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("缺少案例名")?;
        let stop = |reason: &'static str| {
            println!(r#"{{"case":"{case}","stop":"{reason}","commands":0}}"#);
            {
                if !matches!(
                    reason,
                    "selection_observed" | "observed_new" | "no_new_label"
                ) {
                    return Err(format!("视图菜单核验失败：{reason}"));
                }
                self.expanded.set(true);
            }
            unsafe { EndMenu() }.map_err(error)
        };
        if self.saved.get().is_none() {
            let Some(&hwnd) = visible.first() else {
                return Ok(());
            };
            self.saved.set(Some(hwnd));
            if visible.len() != 1 || !active(self.owner) {
                return stop("unverified_owner");
            }
            let Some(menu) = handle(hwnd) else {
                return stop("unverified_hmenu");
            };
            self.shown.set(menu);
            summary(
                self,
                case,
                "popup",
                menu,
                Some(hwnd),
                self.root.get() == menu,
            )?;
            if self.root.get() != menu {
                return stop("hmenu_replaced");
            }
            if !new_items {
                return stop("selection_observed");
            }
            let count = unsafe { GetMenuItemCount(Some(menu)) };
            {
                let mut labels = 0;
                for index in 0..count {
                    labels += usize::from(item(menu, index)?.label == "new");
                }
                if count > 0 && labels == 0 {
                    return stop("no_new_label");
                }
                if labels != 1 {
                    return stop("new_label_ambiguous");
                }
            }
            let Ok(position) = new_position(menu, count) else {
                return stop("new_absent_or_ambiguous");
            };
            self.submenu.set(position);
            return self.key(VK_HOME);
        }
        let top = self.saved.get().unwrap();
        let menu = self.shown.get();
        if !visible.contains(&top) || !active(self.owner) || handle(top) != Some(menu) {
            return stop("owner_or_menu_changed");
        }
        if self.start.elapsed() > Duration::from_secs(5) {
            return stop("dynamic_not_confirmed");
        }
        let position = self.submenu.get();
        if new_position(menu, unsafe { GetMenuItemCount(Some(menu)) }) != Ok(position) {
            return stop("new_changed");
        }
        let sub = unsafe { GetSubMenu(menu, position as i32) };
        if visible.len() > 1 {
            let other = *visible
                .iter()
                .find(|&&w| w != top)
                .ok_or("无法确认新建窗口")?;
            if visible.len() != 2
                || handle(other) != Some(sub)
                || self.child.get() != sub
                || sub.is_invalid()
                || !hilite(menu, position)
            {
                return stop("unverified_child");
            }
            summary(self, case, "new", sub, Some(other), false)?;
            super::super::integration::new_submenu(sub)?;
            return stop("observed_new");
        }
        if self.selected.get() == Some((position, true)) && hilite(menu, position) {
            return self.key(VK_RIGHT);
        }
        self.key(VK_DOWN)
    }
}
