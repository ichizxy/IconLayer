//! Only well-formed values enter the live draft. Intermediate text (e.g. a
//! minus sign, a partial RGB value or an empty name) stays inside the EDIT.
use super::*;

impl Widget {
    pub fn checked(self, page: i32, p: &Panel) -> bool {
        let s = p.style;
        let id = self.id;
        match id {
            PAGE..=LAST_PAGE => id == page,
            MODE..=LAST_MODE => MODES[(id - MODE) as usize].0 == s.layout,
            EDGE..=LAST_EDGE => EDGES[(id - EDGE) as usize].0 == s.edge,
            THEME..=DARK => (id == DARK) == s.dark,
            MATERIAL..=LAST_MATERIAL => MATERIALS[(id - MATERIAL) as usize].0 == s.material,
            HEADER..=LAST_HEADER => HEADERS[(id - HEADER) as usize].0 == s.header,
            LOCK => p.locked,
            LABELS => s.labels,
            COLLAPSED => p.collapsed,
            AUTO => s.auto_collapse,
            _ => false,
        }
    }

    pub fn number(self, p: &Panel) -> i32 {
        let s = p.style;
        let position = &p.placement;
        match self.id % TRACK {
            WIDTH => position.width,
            HEIGHT => position.height,
            X => position.x,
            Y => position.y,
            ALPHA => s.transparency,
            RADIUS => s.radius,
            BORDER => s.border,
            HEAD_SIZE => s.header_height,
            ICON => s.icon_size,
            GAP => s.gap,
            FONT => s.font_size,
            ZOOM => s.zoom,
            DURATION => s.duration_ms,
            DELAY => s.delay_ms,
            _ => unreachable!("unknown numeric field"),
        }
    }

    pub fn text(self, p: &Panel) -> String {
        match self.id {
            NAME => p.active_tab().name.clone(),
            TINT => format!("#{:06X}", p.style.tint),
            ACCENT => format!("#{:06X}", p.style.accent),
            _ => self.number(p).to_string(),
        }
    }

    pub fn input(self, w: &mut Workspace, panel: PanelId, text: &str) -> AppResult<()> {
        let p = w.panel_mut(panel).ok_or("找不到收纳盒")?;
        let text = text.trim();
        match self.id {
            NAME => {
                let tab = p.active;
                return w
                    .rename(tab, text)
                    .map_err(|_| "名称需为 1–64 个字符".into());
            }
            TINT | ACCENT => {
                let digits = text.strip_prefix('#').unwrap_or(text);
                let color = u32::from_str_radix(digits, 16)
                    .ok()
                    .filter(|_| digits.len() == 6 && !digits.starts_with('+'))
                    .ok_or("请输入六位色值，如 #326BE8")?;
                if self.id == TINT {
                    p.style.tint = color;
                } else {
                    p.style.accent = color;
                }
                return Ok(());
            }
            _ => {}
        }
        let Kind::Number(lo, hi) = self.kind else {
            return Err("非数值项".into());
        };
        let v = text
            .parse::<i32>()
            .ok()
            .filter(|v| (lo..=hi).contains(v))
            .ok_or_else(|| format!("{}：{lo} 至 {hi}", self.label))?;
        match self.id {
            WIDTH | HEIGHT | X | Y => {
                let mut place = p.placement.clone();
                match self.id {
                    WIDTH => place.width = v,
                    HEIGHT => place.height = v,
                    X => place.x = v,
                    _ => place.y = v,
                }
                return w.place(panel, place);
            }
            ALPHA => p.style.transparency = v,
            RADIUS => p.style.radius = v,
            BORDER => p.style.border = v,
            HEAD_SIZE => p.style.header_height = v,
            ICON => p.style.icon_size = v,
            GAP => p.style.gap = v,
            FONT => p.style.font_size = v,
            ZOOM => p.style.zoom = v,
            DURATION => p.style.duration_ms = v,
            DELAY => p.style.delay_ms = v,
            _ => unreachable!("unknown numeric field"),
        }
        Ok(())
    }

    pub fn press(self, w: &mut Workspace, panel: PanelId, design: Design) -> AppResult<()> {
        let p = w.panel_mut(panel).ok_or("找不到收纳盒")?;
        let s = &mut p.style;
        let id = self.id;
        match id {
            RESET => {
                // Reset appearance, never the user's arrangement or the other presentation.
                *s = Style {
                    edge: s.edge,
                    ..Style::new(s.layout)
                };
                if let Some(colors) = design.initial_panel_colors() {
                    (s.tint, s.accent) = colors;
                }
            }
            MODE..=LAST_MODE => return w.convert(panel, MODES[(id - MODE) as usize].0),
            LOCK => p.locked = !p.locked,
            EDGE..=LAST_EDGE => {
                let edge = EDGES[(id - EDGE) as usize].0;
                if s.layout == Layout::Dock && edge.vertical() != s.edge.vertical() {
                    std::mem::swap(&mut p.placement.width, &mut p.placement.height);
                }
                s.edge = edge;
            }
            THEME..=DARK => s.dark = id == DARK,
            MATERIAL..=LAST_MATERIAL => s.material = MATERIALS[(id - MATERIAL) as usize].0,
            HEADER..=LAST_HEADER => s.header = HEADERS[(id - HEADER) as usize].0,
            LABELS => s.labels = !s.labels,
            COLLAPSED => p.collapsed = !p.collapsed,
            AUTO => s.auto_collapse = !s.auto_collapse,
            _ => return Err("未知设置项".into()),
        }
        Ok(())
    }
}
