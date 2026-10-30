use crate::domain::{appearance::Appearance, organizer::GroupId};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppearanceItem {
    pub id: GroupId,
    pub name: String,
    pub value: Option<Appearance>,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct AppearanceDraft {
    pub global: Appearance,
    pub boxes: Vec<AppearanceItem>,
    pub selected: Option<GroupId>,
}
