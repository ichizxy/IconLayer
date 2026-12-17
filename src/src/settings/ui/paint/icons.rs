use super::*;
use crate::render::{
    icon_style::{Sample, checkbox},
    selection,
};
use desktop_settings::icons::Check;
use ui_core::raster::Paint;

impl Canvas<'_> {
    pub(super) fn icon_settings(&mut self, d: &Dialog) {
        let l = self.look.layout;
        let a = self.layer.colors;
        let s = d.style();
        let preview = l.icon_preview();
        // A full-bleed sample makes both the cut corners and transparency visible.
        let art = self
            .look
            .sample_art
            .get_or_init(crate::settings::crop::artwork);
        let w = preview.right - preview.left;
        let h = preview.bottom - preview.top;
        let side = ((h - 34).clamp(16, 48) / 8) * 8;
        let top = preview.top + (h - side - 18) / 2;
        let theme = self
            .look
            .sample_theme
            .get_or_init(|| selection::Theme::new(l.dpi as u32));
        self.fill(preview, mix(a.soft, a.accent, 20), self.radius());
        for (i, title) in ["普通", "悬停", "选中"].into_iter().enumerate() {
            let x = preview.left + w * (i as i32 * 2 + 1) / 6;
            let y = top;
            let r = rect(x - side / 2, y, x - side / 2 + side, y + side);
            let selected = i == 2;
            let hot = i == 1;
            let icon = l.scale(r);
            let image = &mut self.layer.image;
            let area = ui_core::Rect {
                left: 0,
                top: 0,
                right: image.w,
                bottom: image.h,
            };
            let mut out = Paint::new(area, l.scale(preview), image.pixels());
            let sample = Sample {
                icon,
                hot,
                selected,
                alpha: 255,
                dpi: l.dpi as _,
                accent: a.accent,
            };
            if sample.draw(&mut out, s) {
                theme.highlight_area(&mut out, l.scale(inset(r, -8, -6)), selected, hot);
            }
            if i != 0 && d.draft.borrow().checkboxes {
                let b = l.scale(rect(r.left - 16, y - 4, r.left - 2, y + 10));
                if s.check == Check::System {
                    selection::check(&mut out, b, selected, theme.checkbox(selected));
                } else {
                    checkbox(&mut out, b, selected, s.check, s.color.unwrap_or(a.accent));
                }
            }
            let art = crate::render::icon_style::crop(
                &art,
                d.shape(),
                d.crop(),
                l.dpi as _,
                icon.right - icon.left,
            );
            out.smooth_icon(art.view(), icon, 255);
            self.text(
                rect(
                    x - 40,
                    r.bottom + 6,
                    x + 40,
                    (r.bottom + 34).min(preview.bottom),
                ),
                title,
                &self.look.body,
                a.ink,
                DT_CENTER,
            );
        }
        for (id, _, name) in STYLE_GROUPS {
            let r = l.at(id);
            self.text(
                rect(l.left(), r.top, r.left, r.bottom),
                name,
                &self.look.body,
                a.ink,
                DT_LEFT,
            );
        }
        for (id, value) in [
            (OPACITY, format!("{}%", s.opacity)),
            (RADIUS, s.radius.to_string()),
        ] {
            let r = l.at(id);
            let left = if id == OPACITY { l.left() } else { r.left - 62 };
            let right = if id == RADIUS {
                preview.right
            } else {
                r.right + 42
            };
            self.text(
                rect(left, r.top, r.left, r.bottom),
                label(id),
                &self.look.body,
                a.ink,
                DT_LEFT,
            );
            self.text(
                rect(r.right, r.top, right, r.bottom),
                &value,
                &self.look.body,
                a.ink,
                DT_RIGHT,
            );
        }
    }
}
