use crate::domain::{dock::DockOptions, organizer::GroupId};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockDraft {
    pub options: Option<DockOptions>,
    pub locked: bool,
    pub opacity: u8,
    pub pass_blank: bool,
}
impl Default for DockDraft {
    fn default() -> Self {
        Self {
            options: None,
            locked: false,
            opacity: 130,
            pass_blank: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockItem {
    pub id: GroupId,
    pub name: String,
    pub draft: DockDraft,
}
