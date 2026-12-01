use super::*;
use crate::window::dock::{Frame, Part};
use organizer::{DockEdge, TileKey};

impl Device {
    pub(super) fn draw_box_decorations(&self, scene: &Scene<'_>) {
        let p = scene.profile;
        for panel in &scene.organizer.panels {
            if let Some((back, next)) = panel.pages {
                for (r, sign, enabled) in [
                    (back, -1.0, panel.page > 0),
                    (next, 1.0, panel.page < panel.last_page),
                ] {
                    let x = (r.left + r.right) as f32 / 2.0;
                    let y = (r.top + r.bottom) as f32 / 2.0;
                    let arm = p.px(4) as f32;
                    if enabled && scene.pointer.is_some_and(|pt| r.contains(pt)) {
                        self.dock_round(
                            Rect {
                                left: r.left + p.px(2),
                                right: r.right - p.px(2),
                                top: r.top + p.px(6),
                                bottom: r.bottom - p.px(6),
                            },
                            p.px(4),
                            color(255, 255, 255, 30),
                            None,
                        );
                    }
                    unsafe {
                        self.ink
                            .SetColor(&color(248, 250, 254, if enabled { 230 } else { 75 }));
                        for offset in [-arm, arm] {
                            self.target.DrawLine(
                                Vector2 {
                                    X: x - sign * arm / 2.0,
                                    Y: y + offset,
                                },
                                Vector2 {
                                    X: x + sign * arm / 2.0,
                                    Y: y,
                                },
                                &self.ink,
                                1.5,
                                None,
                            );
                        }
                    }
                }
            }
            for decoration in &panel.decorations {
                if let Some(visual) = &decoration.visual {
                    let hot = scene.pointer.is_some_and(|pt| {
                        visual.item.icon.contains(pt) || visual.item.label.contains(pt)
                    });
                    self.item(
                        visual,
                        scene,
                        Appearance {
                            hot,
                            opacity: 1.0,
                            ..Default::default()
                        },
                    );
                    // An open corner mark distinguishes an independent pin
                    // from a project owned by this box.
                    let r = visual.icon;
                    let edge = p.px(2).max(1);
                    let size = p.px(8);
                    self.fill(
                        Rect {
                            left: r.right - size,
                            right: r.right,
                            top: r.bottom - edge,
                            bottom: r.bottom,
                        },
                        color(138, 203, 255, 255),
                    );
                    self.fill(
                        Rect {
                            left: r.right - edge,
                            right: r.right,
                            top: r.bottom - size,
                            bottom: r.bottom,
                        },
                        color(138, 203, 255, 255),
                    );
                } else {
                    let q = decoration.cell;
                    let stroke = p.px(1).max(1);
                    let line = if q.right - q.left >= q.bottom - q.top {
                        let y = (q.top + q.bottom - stroke) / 2;
                        Rect {
                            top: y,
                            bottom: y + stroke,
                            ..q
                        }
                    } else {
                        let x = (q.left + q.right - stroke) / 2;
                        Rect {
                            left: x,
                            right: x + stroke,
                            ..q
                        }
                    };
                    self.fill(line, color(211, 225, 241, 128));
                }
            }
        }
    }

    pub(super) fn draw_docks(&self, scene: &Scene<'_>) {
        if scene.docks.is_empty() {
            return;
        }
        unsafe {
            self.target
                .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            self.target.PushAxisAlignedClip(
                &rect(scene.profile.grid.bounds),
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
        }
        for frame in scene.docks {
            self.dock_plate(
                frame,
                scene.profile,
                scene.dock_target == Some(frame.dock.id),
            );
        }
        unsafe {
            self.target.PopAxisAlignedClip();
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        }
    }

    fn dock_plate(&self, frame: &Frame<'_>, profile: &Profile, targeted: bool) {
        let alpha = |a: u8| (a as f32 * frame.opacity).round() as u8;
        let p = |v: i32| profile.px(v).max(1);
        let horizontal = matches!(frame.dock.settings.edge, DockEdge::Top | DockEdge::Bottom);
        if frame.dock.settings.auto_hide && frame.opacity < 1.0 {
            let h = frame.handle;
            let x = (h.left + h.right) / 2;
            let y = (h.top + h.bottom) / 2;
            let marker = if horizontal {
                Rect {
                    left: x - p(20),
                    right: x + p(20),
                    top: y - p(1),
                    bottom: y + p(2),
                }
            } else {
                Rect {
                    left: x - p(1),
                    right: x + p(2),
                    top: y - p(20),
                    bottom: y + p(20),
                }
            };
            self.dock_round(marker, p(2), color(177, 218, 255, 228 - alpha(228)), None);
        }
        if frame.opacity <= 0.0 {
            return;
        }
        self.dock_round(
            frame.plate,
            p(14),
            color(32, 34, 38, alpha(246)),
            Some(if targeted {
                color(126, 195, 255, alpha(255))
            } else {
                color(255, 255, 255, alpha(72))
            }),
        );
        for tile in &frame.tiles {
            let center = Point {
                x: (tile.cell.left + tile.cell.right) / 2,
                y: (tile.cell.top + tile.cell.bottom) / 2,
            };
            let item = &frame.dock.tiles[tile.index];
            if matches!(item.key, TileKey::Separator { .. }) {
                self.fill(tile.image, color(217, 224, 235, alpha(119)));
                continue;
            }
            if tile.hot {
                let x = center.x;
                let y = center.y;
                self.dock_round(
                    Rect {
                        left: x - p(23),
                        right: x + p(23),
                        top: y - p(23),
                        bottom: y + p(23),
                    },
                    p(9),
                    color(139, 184, 220, alpha(42)),
                    None,
                );
            }
            if let Some(icon) = item.entry.and_then(|id| self.icons.get(&id)) {
                unsafe {
                    self.target.DrawBitmap(
                        icon,
                        Some(&rect(tile.image)),
                        frame.opacity,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
            } else {
                let symbol = Rect {
                    left: center.x - p(8),
                    right: center.x + p(8),
                    top: center.y - p(9),
                    bottom: center.y + p(9),
                };
                self.dock_round(
                    symbol,
                    p(3),
                    color(255, 255, 255, alpha(20)),
                    Some(color(255, 255, 255, alpha(80))),
                );
            }
        }

        let menu = frame.menu;
        let center = Point {
            x: (menu.left + menu.right) / 2,
            y: (menu.top + menu.bottom) / 2,
        };
        self.dock_control(menu, Part::Menu, frame, profile);
        for offset in [-5, 0, 5] {
            let x = center.x + offset * p(1);
            self.dock_round(
                Rect {
                    left: x - p(1),
                    right: x + p(1),
                    top: center.y - p(1),
                    bottom: center.y + p(1),
                },
                p(1),
                color(241, 244, 250, alpha(242)),
                None,
            );
        }
        if let Some((before, next)) = frame.pages {
            for (control, part, sign, enabled) in [
                (before, Part::Previous, -1, frame.page > 0),
                (next, Part::Next, 1, frame.page < frame.last_page),
            ] {
                if enabled {
                    self.dock_control(control, part, frame, profile);
                }
                let a = p(4) as f32;
                let b = a * 0.62;
                let x = (control.left + control.right) as f32 / 2.0;
                let y = (control.top + control.bottom) as f32 / 2.0;
                let s = sign as f32;
                let vertex = if horizontal {
                    Vector2 { X: x + b * s, Y: y }
                } else {
                    Vector2 { X: x, Y: y + b * s }
                };
                unsafe {
                    self.ink
                        .SetColor(&color(248, 250, 254, alpha(if enabled { 235 } else { 78 })));
                    for arm in [-a, a] {
                        let end = if horizontal {
                            Vector2 {
                                X: x - b * s,
                                Y: y + arm,
                            }
                        } else {
                            Vector2 {
                                X: x + arm,
                                Y: y - b * s,
                            }
                        };
                        self.target.DrawLine(
                            end,
                            vertex,
                            &self.ink,
                            (profile.dpi as f32 * 1.4 / 96.).max(1.),
                            None,
                        );
                    }
                }
            }
        }
    }

    fn dock_control(&self, control: Rect, part: Part, frame: &Frame<'_>, profile: &Profile) {
        if frame.hot != Some(part) {
            return;
        }
        let pad = profile.px(2).max(1);
        let r = Rect {
            left: control.left + pad,
            right: control.right - pad,
            top: control.top + pad,
            bottom: control.bottom - pad,
        };
        self.dock_round(
            r,
            profile.px(6),
            color(191, 213, 232, (44.0 * frame.opacity) as u8),
            None,
        );
    }

    pub(super) fn dock_round(
        &self,
        mut bounds: Rect,
        radius: i32,
        fill: D2D1_COLOR_F,
        outline: Option<D2D1_COLOR_F>,
    ) {
        if bounds.left >= bounds.right || bounds.top >= bounds.bottom {
            return;
        }
        let r = D2D1_ROUNDED_RECT {
            rect: rect(bounds),
            radiusX: radius as f32,
            radiusY: radius as f32,
        };
        unsafe {
            self.ink.SetColor(&fill);
            self.target.FillRoundedRectangle(&r, &self.ink);
            if let Some(color) = outline {
                bounds.right -= 1;
                bounds.bottom -= 1;
                let r = D2D1_ROUNDED_RECT {
                    rect: rect(bounds),
                    ..r
                };
                self.ink.SetColor(&color);
                self.target.DrawRoundedRectangle(&r, &self.ink, 1., None);
            }
        }
    }
}
