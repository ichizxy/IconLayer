use super::*;
use desktop_settings::icons::{Check, Hover, Plate, Scope, Selected, Shape, Style};
use windows::Win32::UI::Controls::Dialogs::*;

#[derive(Default, Clone, Copy)]
pub(super) struct Target {
    scope: Scope,
    parent: Scope,
}
#[derive(Default)]
pub(crate) struct IconTargets(Vec<(String, Target)>);
impl IconTargets {
    pub(crate) fn from_desktop(d: &crate::model::Desktop) -> Self {
        let mut targets = Vec::new();
        let mut add = |name, target| targets.push((name, target));
        let panels = &d.board.workspace().panels;
        for p in panels {
            add(
                format!("容器 · {}", p.active_tab().name),
                Target {
                    scope: Scope::Panel(p.id),
                    parent: Scope::Global,
                },
            );
        }
        for id in 0..d.layout_items().len() {
            let Some(scope) = crate::render::icon_style::item_scope(d, id) else {
                continue;
            };
            let parent = d
                .board
                .owner(id)
                .and_then(|tab| panels.iter().find(|p| p.tabs.iter().any(|t| t.id == tab)))
                .map_or(Scope::Global, |p| Scope::Panel(p.id));
            add(
                format!("图标 · {}", d.display_name(id)),
                Target { scope, parent },
            );
        }
        Self(targets)
    }
}
impl Dialog {
    pub(super) fn load_targets(&self) -> AppResult<()> {
        let combo = child(self.hwnd, ICON_SCOPE);
        if let Some(choices) = self.targets.get() {
            let count = send(combo, CB_GETCOUNT, 0, 0);
            if count == 1 {
                for (name, _) in &choices.0 {
                    let name = HSTRING::from(name);
                    if send(combo, CB_ADDSTRING, 0, name.as_ptr() as _) < 0 {
                        return Err("无法添加图标样式范围".into());
                    }
                }
            }
        }
        Ok(())
    }
    pub(super) fn create_icons(&self) -> AppResult<()> {
        self.add(WC_BUTTON, ICONS, WS_GROUP | WS_TABSTOP)?;
        let combo = self.add(
            WC_COMBOBOX,
            ICON_SCOPE,
            WS_GROUP | WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as _),
        )?;
        send(combo, CB_ADDSTRING, 0, w!("全部图标").0 as _);
        send(combo, CB_SETCURSEL, 0, 0);
        self.add(WC_BUTTON, ICON_RESET, WS_GROUP | WS_TABSTOP)?;
        for (start, end, _) in STYLE_GROUPS {
            for id in start..=end {
                let mut flags = WINDOW_STYLE((BS_PUSHLIKE | BS_AUTORADIOBUTTON) as _);
                if id == start {
                    flags |= WS_GROUP;
                }
                self.add(WC_BUTTON, id, flags)?;
            }
            if start == SHAPE {
                self.add(WC_BUTTON, ADJUST, WS_GROUP | WS_TABSTOP)?;
            }
        }
        for (id, max) in [(OPACITY, 100), (RADIUS, 32)] {
            let h = self.add(
                TRACKBAR_CLASSW,
                id,
                WS_GROUP | WS_TABSTOP | WINDOW_STYLE(TBS_NOTICKS | TBS_FIXEDLENGTH),
            )?;
            theme::style_track(h)?;
            send(h, TBM_SETRANGEMAX, 0, max);
            send(h, TBM_SETPAGESIZE, 0, if id == OPACITY { 5 } else { 2 });
        }
        self.sync_icons();
        Ok(())
    }
    fn target(&self) -> Target {
        let i = send(child(self.hwnd, ICON_SCOPE), CB_GETCURSEL, 0, 0);
        self.targets
            .get()
            .and_then(|t| t.0.get((i - 1) as usize))
            .map_or(Target::default(), |v| v.1)
    }
    pub(super) fn crop(&self) -> desktop_settings::icons::Crop {
        let t = self.target();
        self.draft.borrow().icons.crop(t.scope, t.parent)
    }
    pub(super) fn adjust(&self) -> AppResult<()> {
        let t = self.target();
        let (parent, local) = {
            let d = self.draft.borrow();
            let inherited = if t.scope == Scope::Global {
                Default::default()
            } else {
                d.icons.crop(t.parent, Scope::Global)
            };
            (inherited, d.icons.crops.get(&t.scope).copied())
        };
        let colors = self.look.borrow().palette();
        let value = crate::settings::crop::edit(self.hwnd, colors, self.shape(), parent, local)?;
        self.draft.borrow_mut().icons.set_crop(t.scope, value);
        invalidate(self.hwnd);
        Ok(())
    }
    pub(super) fn shape(&self) -> Shape {
        let t = self.target();
        self.draft.borrow().icons.shape(t.scope, t.parent)
    }
    pub(super) fn style(&self) -> Style {
        let t = self.target();
        self.draft.borrow().icons.resolve(t.scope, t.parent)
    }
    pub(super) fn sync_icons(&self) {
        let s = self.style();
        unsafe {
            let _ = EnableWindow(child(self.hwnd, ADJUST), self.shape() != Shape::Original);
        }
        for ((start, end, _), idx) in STYLE_GROUPS.into_iter().zip([
            self.shape() as i32,
            s.plate as i32,
            s.hover as i32,
            s.selected as i32,
            s.check as i32,
            i32::from(s.color.is_some()),
        ]) {
            for id in start..=end {
                let h = child(self.hwnd, id);
                let on = id == start + idx;
                send(h, BM_SETCHECK, on as usize, 0);
                unsafe {
                    let bits = GetWindowLongW(h, GWL_STYLE);
                    let tab = WS_TABSTOP.0 as i32;
                    SetWindowLongW(h, GWL_STYLE, if on { bits | tab } else { bits & !tab });
                }
                invalidate(h);
            }
        }
        for (id, n) in [(OPACITY, s.opacity), (RADIUS, s.radius)] {
            send(child(self.hwnd, id), TBM_SETPOS, 1, n as _);
        }
        self.select();
        invalidate(self.hwnd);
    }
    pub(super) fn style_command(&self, id: i32) {
        let t = self.target();
        let mut s = self.style();
        match id {
            ICON_RESET => {
                self.draft.borrow_mut().icons.reset(t.scope);
                self.sync_icons();
                return;
            }
            SHAPE..=SHAPE_END => {
                self.draft
                    .borrow_mut()
                    .icons
                    .set_shape(t.scope, Some(Shape::ALL[(id - SHAPE) as usize]));
                self.sync_icons();
                return;
            }
            PICK => {
                let mut colors = [COLORREF(0xffffff); 16];
                let c = s
                    .color
                    .unwrap_or_else(|| self.look.borrow().palette().accent);
                let mut chooser = CHOOSECOLORW {
                    lStructSize: size_of::<CHOOSECOLORW>() as _,
                    hwndOwner: self.hwnd,
                    rgbResult: theme::rgb(c),
                    lpCustColors: colors.as_mut_ptr(),
                    Flags: CC_RGBINIT | CC_FULLOPEN,
                    ..Default::default()
                };
                if unsafe { ChooseColorW(&mut chooser) }.as_bool() {
                    s.color = Some(theme::rgb(chooser.rgbResult.0).0);
                } else {
                    self.sync_icons();
                    return;
                }
            }
            FOLLOW => s.color = None,
            _ if id < HOVER => s.plate = Plate::ALL[(id - PLATE) as usize],
            _ if id < SELECTED => s.hover = Hover::ALL[(id - HOVER) as usize],
            _ if id < CHECK_SHAPE => s.selected = Selected::ALL[(id - SELECTED) as usize],
            _ => s.check = Check::ALL[(id - CHECK_SHAPE) as usize],
        }
        self.draft.borrow_mut().icons.set(t.scope, s);
        self.sync_icons();
    }
    pub(super) fn style_scroll(&self, h: HWND) {
        let mut s = self.style();
        let value = send(h, WM_USER, 0, 0) as u8;
        if h == child(self.hwnd, OPACITY) {
            s.opacity = value;
        } else if h == child(self.hwnd, RADIUS) {
            s.radius = value;
        } else {
            return;
        }
        invalidate(h);
        if s != self.style() {
            let t = self.target();
            self.draft.borrow_mut().icons.set(t.scope, s);
            invalidate(self.hwnd);
        }
    }
}
