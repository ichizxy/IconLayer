use super::*;
use crate::{model::board::PanelFrame, pixels::Dib, shelf::Edge};

const AREA: RECT = RECT {
    left: 12,
    top: 8,
    right: 508,
    bottom: 164,
};

impl Preview {
    pub(in super::super) fn frame(&self) -> &PanelFrame {
        &self.stage.as_ref().unwrap().desktop.board.frames()[0]
    }

    fn advance(&mut self, ms: u64) {
        self.tick(self.last.unwrap() + Duration::from_millis(ms));
    }
}

#[test]
fn real_slots_hit_scroll_and_repaint_without_motion() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (mut ws, id) = super::super::tests::fixture()?;
        let panel = ws.panel_mut(id).unwrap();
        let mut sample = Preview::default();
        let mut target = Dib::new(520, 172)?;
        for (layout, edge) in [
            (Layout::Grid, Edge::Free),
            (Layout::List, Edge::Free),
            (Layout::Details, Edge::Free),
            (Layout::Dock, Edge::Bottom),
            (Layout::Dock, Edge::Left),
        ] {
            panel.style = Style {
                edge,
                ..Style::new(layout)
            };
            sample.sync(panel, Design::INITIAL, 96, AREA, false)?;
            sample.paint(target.dc)?;
            let before = target.image();
            assert_eq!(before.data[0], 0);
            assert!(sample.frame().scroll.is_some());
            let slot = sample.frame().slots[0];
            let p = slot.icon.middle();
            let at = POINT {
                x: p.x + AREA.left,
                y: p.y + AREA.top,
            };
            assert!(sample.hover(Some(at)));
            assert!(
                sample.frame().slots[0].icon.right - sample.frame().slots[0].icon.left
                    > slot.icon.right - slot.icon.left
            );
            sample.paint(target.dc)?;
            assert_ne!(before.data.as_slice(), target.pixels());
            if let Some(dir) = std::env::var_os("ICON_LAYER_CONTAINERS_CAPTURE") {
                let path =
                    std::path::Path::new(&dir).join(format!("sample-{layout:?}-{edge:?}.png"));
                target
                    .image()
                    .write(std::fs::File::create_new(path).map_err(|e| e.to_string())?)?;
            }
            sample.hover(None);
            assert!(sample.wheel(-30, false));
            assert_ne!(sample.frame().slots[0].bounds, slot.bounds);
            assert!(sample.wheel(30, false));
            assert_eq!(sample.frame().slots[0].bounds, slot.bounds);
            assert!(!sample.active());
        }
        Ok(())
    })
}

#[test]
fn parameter_changes_play_one_real_gesture_then_stop() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (mut ws, id) = super::super::tests::fixture()?;
        let panel = ws.panel_mut(id).unwrap();
        let mut sample = Preview::default();
        panel.style = Style::new(Layout::Dock);
        sample.sync(panel, Design::INITIAL, 96, AREA, true)?;
        assert!(!sample.active());
        if !sample.animate {
            return Ok(());
        }
        panel.style.hover_ms = 300;
        panel.style.duration_ms = 0;
        sample.sync(panel, Design::INITIAL, 96, AREA, true)?;
        assert!(sample.active());
        sample.advance(310);
        assert!(
            sample
                .frame()
                .slots
                .iter()
                .any(|s| sample.frame().lifted(s))
        );
        sample.advance(500);
        sample.advance(310);
        assert!(!sample.active());
        assert!(sample.frame().hot.is_none());
        for edge in [false, true] {
            if edge {
                panel.style.edge_speed = 7
            } else {
                panel.style.scroll_ms = 400
            }
            sample.sync(panel, Design::INITIAL, 96, AREA, true)?;
            let start = sample.frame().slots[0];
            sample.advance(80);
            assert_ne!(sample.frame().slots[0], start);
            sample.advance(500);
            sample.advance(500);
            assert!(!sample.active());
        }
        Ok(())
    })
}

#[test]
fn rapid_updates_keep_the_elapsed_hover_and_wheel_progress() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (mut ws, id) = super::super::tests::fixture()?;
        let panel = ws.panel_mut(id).unwrap();
        let mut sample = Preview::default();
        let mut target = Dib::new(520, 172)?;
        panel.style = Style {
            hover_ms: 2000,
            scroll_ms: 2000,
            ..Style::new(Layout::Dock)
        };
        sample.sync(panel, Design::INITIAL, 96, AREA, true)?;
        if !sample.animate {
            return Ok(());
        }
        for wheel in [false, true] {
            let mut now = sample.last.unwrap();
            let mut frames = Vec::new();
            // No intervening clock ticks: even if the slider owns the whole
            // message queue, each sync must show the gesture's current pose.
            for i in 0..5 {
                if wheel {
                    panel.style.wheel_distance = 90 + i * 12;
                } else {
                    panel.style.zoom = 60 + i * 12;
                }
                sample.sync_at(panel, Design::INITIAL, 96, AREA, true, now)?;
                sample.paint(target.dc)?;
                frames.push(target.image());
                now += Duration::from_millis(100);
            }
            assert!(frames.windows(2).all(|w| w[0].data != w[1].data));
            if wheel {
                assert!(sample.frame().slots[0].bounds.left < sample.frame().content.left);
            } else {
                assert!(
                    sample
                        .frame()
                        .slots
                        .iter()
                        .any(|s| sample.frame().lifted(s))
                );
            }
            sample.advance(3000);
            sample.advance(3000);
            assert!(!sample.active());
        }
        Ok(())
    })
}

#[test]
fn expansion_uses_transition_duration_even_with_instant_hover() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (mut ws, id) = super::super::tests::fixture()?;
        let panel = ws.panel_mut(id).unwrap();
        let mut sample = Preview::default();
        panel.style.hover_ms = 0;
        sample.sync(panel, Design::INITIAL, 96, AREA, true)?;
        if !sample.animate {
            return Ok(());
        }
        panel.style.duration_ms = 800;
        sample.sync(panel, Design::INITIAL, 96, AREA, true)?;
        let mut target = Dib::new(520, 172)?;
        sample.paint(target.dc)?;
        let start = target.image();
        sample.advance(250);
        sample.paint(target.dc)?;
        assert!(sample.active());
        assert!((1..255).contains(&sample.frame().paint.closed));
        assert!(start.data != target.pixels());
        sample.advance(550);
        assert_eq!(sample.frame().paint.closed, 0);
        assert!(!sample.active());
        Ok(())
    })
}

#[test]
fn short_dock_keeps_lens_and_name_clear_without_rescaling_on_hover() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (mut ws, id) = super::super::tests::fixture()?;
        let panel = ws.panel_mut(id).unwrap();
        let mut sample = Preview::default();
        let area = RECT {
            right: 382,
            bottom: 100,
            ..Default::default()
        };
        for edge in [Edge::Bottom, Edge::Top, Edge::Free] {
            panel.style = Style {
                edge,
                ..Style::new(Layout::Dock)
            };
            sample.sync(panel, Design::Day, 96, area, false)?;
            let rest = sample.frame().bounds;
            for (zoom, lift) in [(65, -1), (120, 32)] {
                panel.style.zoom = zoom;
                panel.style.lens_lift = lift;
                sample.sync(panel, Design::Day, 96, area, false)?;
                let frame = sample.frame();
                if zoom == 65 {
                    assert_eq!(frame.bounds, rest);
                }
                let bounds = frame.bounds;
                let i = frame.slots.len() / 2;
                let p = frame.slots[i].icon.middle();
                sample.hover(Some(POINT { x: p.x, y: p.y }));
                let frame = sample.frame();
                assert_eq!(frame.bounds, bounds);
                let lens = frame.lens_footprint(&frame.slots[i]);
                let room = if edge == Edge::Top {
                    area.bottom - lens.bottom
                } else {
                    lens.top
                };
                assert!(room >= 34 * frame.dpi as i32 / 96, "{edge:?} {zoom} {room}");
                sample.hover(None);
            }
        }
        Ok(())
    })
}

#[test]
fn extreme_styles_still_show_artwork_in_a_compact_view() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (mut ws, id) = super::super::tests::fixture()?;
        let panel = ws.panel_mut(id).unwrap();
        let mut sample = Preview::default();
        let target = Dib::new(362, 68)?;
        let area = RECT {
            right: target.w,
            bottom: target.h,
            ..Default::default()
        };
        for layout in [Layout::Grid, Layout::List, Layout::Dock] {
            panel.style = Style {
                layout,
                edge: if layout == Layout::Dock {
                    Edge::Right
                } else {
                    Edge::Free
                },
                icon_size: 192,
                zoom: 200,
                gap: 128,
                font_size: 48,
                radius: 128,
                header_height: 128,
                border: 12,
                ..Style::default()
            };
            sample.sync(panel, Design::Native, 144, area, false)?;
            sample.paint(target.dc)?;
            let frame = sample.frame();
            assert!(frame.content.contains(frame.slots[0].icon.middle()));
            assert!(frame.scroll.is_some());
        }
        Ok(())
    })
}
