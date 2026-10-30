/// Editable draft. Startup registration is unavailable in fixture/preview mode or
/// when its current value cannot be safely read. Cancel never commits the draft.
#[derive(Clone, Debug)]
pub struct SettingsDraft {
    pub enabled: bool,
    pub shown: bool,
    pub double_click_desktop: bool,
    pub hotkey: bool,
    pub shortcuts: crate::domain::shortcuts::Shortcuts,
    pub animation_fps: crate::domain::preferences::FrameRate,
    pub startup: Option<bool>,
    pub startup_note: String,
    pub error: String,
    pub page: SettingsPage,
    /// Frontmost first. Names are draft labels; persistent identity is the ID.
    pub layers: Vec<LayerItem>,
    pub layer_defaults: Vec<crate::domain::organizer::GroupId>,
    pub docks: Vec<super::dock::DockItem>,
    pub appearance: super::appearance::AppearanceDraft,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerItem {
    pub id: crate::domain::organizer::GroupId,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    General,
    Animation,
    Shortcuts,
    Startup,
    Layers,
    Dock,
    Appearance,
}
impl SettingsPage {
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Animation,
        Self::Shortcuts,
        Self::Startup,
        Self::Layers,
        Self::Dock,
        Self::Appearance,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::General => "常规",
            Self::Animation => "动画",
            Self::Shortcuts => "快捷键",
            Self::Startup => "开机启动",
            Self::Layers => "显示顺序",
            Self::Dock => "Dock",
            Self::Appearance => "外观",
        }
    }
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|page| *page == self).unwrap_or(0)
    }
}
