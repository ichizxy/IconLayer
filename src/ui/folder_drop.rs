use super::box_view::{BoxView, Hit};
use crate::{application::box_session::BoxSession, domain::layout::Rect};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderDropSpot {
    pub id: u64,
    pub before: bool,
    pub marker: Rect,
}
impl BoxView {
    pub fn folder_drop_spot(&self, app: &BoxSession, x: i32, y: i32) -> Option<FolderDropSpot> {
        let Hit::Folder(id) = self.hit(app, x, y) else {
            return None;
        };
        let index = app.folder_index(id)?;
        let rect = self.item_rect(app, index.checked_sub(self.first_index(app))?);
        let vertical = app
            .presentation
            .dock
            .as_ref()
            .map_or(self.columns(app) == 1, |d| d.options.vertical());
        let before = if vertical {
            y - rect.y < rect.height / 4
        } else {
            x - rect.x < rect.width / 4
        };
        let marker = if before {
            if vertical {
                Rect {
                    height: self.px(3).min(rect.height),
                    ..rect
                }
            } else {
                Rect {
                    width: self.px(3).min(rect.width),
                    ..rect
                }
            }
        } else {
            rect
        };
        Some(FolderDropSpot { id, before, marker })
    }
}
