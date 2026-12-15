//! Bind already filtered textures to the visible scene. Only the host
//! decides when an external frame is eligible for a given canvas.
use super::{Arc, Canvas, Rect, Scene, Wallpaper};
use ui_core::damage::{Damage, GlassChange};

fn change(
    before: Option<&Wallpaper>,
    after: Option<&Wallpaper>,
    clip: Rect,
) -> Option<GlassChange> {
    match (before, after) {
        (Some(a), Some(b)) if std::ptr::eq(a, b) => None,
        (Some(a), Some(b)) => b.changed(a, clip).map(GlassChange::Photo),
        (None, None) => None,
        _ => Some(GlassChange::Source),
    }
}

impl Scene {
    pub(super) fn wallpaper_damage(&self, old: &Self, bounds: Rect, dirty: &mut Damage) {
        if self.wallpaper.is_none() && old.wallpaper.is_none() {
            return;
        }
        for pane in self.panels.glass(bounds) {
            dirty.glass(pane, |clip| {
                change(old.wallpaper.as_deref(), self.wallpaper.as_deref(), clip)
            });
        }
    }
}

impl Canvas {
    pub(crate) fn wallpaper_bounds(&self) -> Option<Rect> {
        self.desktop_theme.as_ref()?;
        let scene = self.previous.as_ref()?;
        (self.contrast.is_none()
            && scene.contrast.is_none()
            && scene.panels.glass(self.bounds).next().is_some())
        .then_some(self.bounds)
    }

    pub(crate) fn set_wallpaper(&mut self, frame: Option<Arc<Wallpaper>>) -> bool {
        if frame.as_ref().is_some_and(|f| {
            f.bounds() != self.bounds
                || self.desktop_theme.is_none()
                || self.contrast.is_some()
                || self.previous.is_some() && self.wallpaper_bounds().is_none()
        }) {
            return false;
        }
        let old = std::mem::replace(&mut self.wallpaper, frame);
        // Keep the latest texture even when every visible pane is unchanged:
        // a subsequent move can expose pixels outside the current footprints.
        if let Some(scene) = &self.previous {
            scene
                .panels
                .glass(self.bounds)
                .any(|r| change(old.as_deref(), self.wallpaper.as_deref(), r).is_some())
        } else {
            change(old.as_deref(), self.wallpaper.as_deref(), self.bounds).is_some()
        }
    }
}
