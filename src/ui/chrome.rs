use super::box_view::{BoxView, Hit};
use crate::application::box_session::BoxSession;
impl BoxView {
    pub fn has_title(&self, app: &BoxSession) -> bool {
        app.presentation.dock.is_none()
            && (app.presentation.desktop.is_none() || app.desktop_preview)
            && app.appearance.title_visible
    }
    pub fn has_status(&self, app: &BoxSession) -> bool {
        self.has_title(app) && app.appearance.status_visible
    }
    pub fn titleless(&self, app: &BoxSession) -> bool {
        app.presentation.dock.is_none()
            && app.presentation.desktop.is_none()
            && !app.appearance.title_visible
    }
    /// Alt-drag provides movement without reserving an invisible title strip.
    /// Blank pass-through still requires an interactive item or resize edge.
    pub fn pointer_hit(&self, app: &BoxSession, x: i32, y: i32, alt: bool) -> Hit {
        let hit = self.hit(app, x, y);
        if alt
            && self.titleless(app)
            && self.interactive(app, x, y)
            && !matches!(hit, Hit::Outside | Hit::Resize)
        {
            Hit::Title
        } else {
            hit
        }
    }
}
