//! A single, disposable board. Only the title and presentation cross from the
//! editor; the desktop, item identities, scroll position and pixels are local.
use super::{AppResult, Design, Layout, Style, Workspace, error, theme};
use crate::{
    model::{Point, Rect, board::Board},
    motion_preview::sample::{ITEMS, Stage},
    render::{Background, Canvas, Contrast},
    screens::Monitor,
    shelf::{Panel, Placement},
};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{BitBlt, HDC, SRCCOPY},
};

mod demo;
mod layout;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Preview {
    stage: Option<Stage>,
    area: RECT,
    dpi: i32,
    animate: bool,
    pointer: Option<Point>,
    last: Option<Instant>,
    demo: Option<demo::Playback>,
}

impl Preview {
    pub(super) fn sync(
        &mut self,
        panel: &Panel,
        design: Design,
        dpi: i32,
        area: RECT,
        animate: bool,
    ) -> AppResult<()> {
        self.sync_at(panel, design, dpi, area, animate, Instant::now())
    }

    fn sync_at(
        &mut self,
        panel: &Panel,
        design: Design,
        dpi: i32,
        area: RECT,
        animate: bool,
        now: Instant,
    ) -> AppResult<()> {
        let bounds = Rect {
            right: area.right - area.left,
            bottom: area.bottom - area.top,
            ..Default::default()
        };
        if bounds.right <= 0 || bounds.bottom <= 0 {
            *self = Self::default();
            return Ok(());
        }
        let contrast = Contrast::detect();
        let animate = animate && contrast.is_none();
        // Never put the example to sleep while the user edits its controls.
        let style = Style {
            auto_collapse: false,
            ..panel.style
        };
        let title = &panel.active_tab().name;
        let previous = self.stage.as_ref().map(|s| &s.desktop.board.frames()[0]);
        if self.area == area
            && self.dpi == dpi
            && self.animate == animate
            && self
                .stage
                .as_ref()
                .is_some_and(|s| s.canvas.contrast == contrast)
            && previous.is_some_and(|p| p.design == design && p.style == style && p.name == *title)
        {
            return Ok(());
        }
        let old = previous.map(|p| p.style);
        if self.stage.is_none() {
            // The sample's loose-item grid is never shown. Keep its stock
            // artwork and measured names even when the preview moves displays.
            self.stage = Some(Stage::new(96, false)?);
        }
        let stage = self.stage.as_mut().unwrap();
        if stage.canvas.bounds != bounds || stage.canvas.contrast != contrast {
            let bg = contrast.map_or(Background::Preview, |hc| Background::Solid(hc.window));
            stage.canvas = Canvas::new(bounds, bg)?;
            stage.canvas.contrast = contrast;
        }
        let desktop = &mut stage.desktop;
        let (workspace, monitor) =
            layout::fit(desktop.layout_items(), style, title, bounds, dpi, design)?;
        desktop.board.set_design(design);
        desktop.install_board(workspace, &[monitor], animate);
        if self.area != area {
            self.pointer = None;
        }
        self.area = area;
        self.dpi = dpi;
        self.animate = animate;
        let previous = self.demo.take();
        if let Some(at) = self.pointer {
            desktop.move_to(at);
        } else if animate && let Some(old) = old {
            self.demo = demo::play(desktop, old, previous, now);
            desktop.sync_board();
        }
        self.last = Some(now);
        Ok(())
    }

    pub(super) fn icons(
        &mut self,
        style: desktop_settings::icons::Style,
        shape: super::IconShape,
        crop: desktop_settings::icons::Crop,
    ) {
        if let Some(stage) = &mut self.stage {
            let icons = &mut stage.canvas.icons;
            if icons.crop(super::IconScope::Global, super::IconScope::Global) != crop
                || icons.global != style
                || icons.shape(super::IconScope::Global, super::IconScope::Global) != shape
            {
                let styles = std::sync::Arc::make_mut(icons);
                styles.global = style;
                styles.set_crop(super::IconScope::Global, Some(crop));
                styles.set_shape(super::IconScope::Global, Some(shape));
            }
        }
    }
    pub(super) fn paint(&mut self, dc: HDC) -> AppResult<()> {
        let Some(stage) = &mut self.stage else {
            return Ok(());
        };
        stage.draw(false, if theme::system_dark() { 0 } else { 255 })?;
        let dib = &stage.canvas.dib;
        unsafe {
            BitBlt(
                dc,
                self.area.left,
                self.area.top,
                dib.w,
                dib.h,
                Some(dib.dc),
                0,
                0,
                SRCCOPY,
            )
        }
        .map_err(error)
    }

    pub(super) fn hover(&mut self, point: Option<POINT>) -> bool {
        let Some(stage) = &mut self.stage else {
            return false;
        };
        let next = point
            .map(|p| Point {
                x: p.x - self.area.left,
                y: p.y - self.area.top,
            })
            .filter(|&p| stage.canvas.bounds.contains(p));
        if self.pointer == next {
            return false;
        }
        self.pointer = next;
        let desktop = &mut stage.desktop;
        if !desktop.board.animating() {
            self.last = Some(Instant::now());
        }
        if self.demo.take().is_some_and(|d| d.held()) {
            desktop.board.drop_feedback(None);
            desktop.sync_board();
        }
        if let Some(at) = next {
            desktop.move_to(at)
        } else {
            desktop.leave();
            true
        }
    }

    pub(super) fn wheel(&mut self, delta: i32, horizontal: bool) -> bool {
        let Some(stage) = &mut self.stage else {
            return false;
        };
        let desktop = &mut stage.desktop;
        let board = &mut desktop.board;
        if self.demo.take().is_some_and(|d| d.held()) {
            board.drop_feedback(None);
        }
        if !board.animating() {
            self.last = Some(Instant::now());
        }
        // The entire preview is one scroll target, including its margins.
        let f = &board.frames()[0];
        let point = self
            .pointer
            .filter(|&p| f.content.contains(p))
            .unwrap_or(f.content.middle());
        let handled =
            horizontal && board.pan_details(point, delta) || board.wheel_delta(point, delta);
        if !self.animate || self.pointer != Some(point) {
            board.leave();
            if let Some(p) = self.pointer {
                board.move_to(p);
            }
        }
        desktop.sync_board();
        handled
    }

    pub(super) fn active(&self) -> bool {
        self.demo.is_some_and(|d| d.held())
            || self
                .stage
                .as_ref()
                .is_some_and(|s| s.desktop.board.animating())
    }

    pub(super) fn tick(&mut self, now: Instant) -> bool {
        let Some(stage) = &mut self.stage else {
            return false;
        };
        let desktop = &mut stage.desktop;
        let dt = now.saturating_duration_since(self.last.replace(now).unwrap_or(now));
        let mut changed = desktop.board.tick(dt);
        if self.demo.is_some_and(|d| d.done(now)) {
            self.demo = None;
            desktop.board.drop_feedback(None);
            changed = true;
        }
        if changed {
            desktop.sync_board();
        }
        changed
    }
}
