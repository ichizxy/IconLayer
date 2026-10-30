use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Key {
    Character(char),
    Function(u8),
    Space,
    Enter,
    Escape,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
}
impl Key {
    pub fn label(self) -> String {
        match self {
            Self::Character(c) => c.to_string(),
            Self::Function(n) => format!("F{n}"),
            Self::Space => "Space".into(),
            Self::Enter => "Enter".into(),
            Self::Escape => "Esc".into(),
            Self::Tab => "Tab".into(),
            Self::Left => "←".into(),
            Self::Right => "→".into(),
            Self::Up => "↑".into(),
            Self::Down => "↓".into(),
            Self::Home => "Home".into(),
            Self::End => "End".into(),
            Self::PageUp => "PageUp".into(),
            Self::PageDown => "PageDown".into(),
            Self::Insert => "Insert".into(),
            Self::Delete => "Delete".into(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Chord {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: Key,
}
impl Default for Chord {
    fn default() -> Self {
        Self {
            control: true,
            alt: true,
            shift: false,
            win: false,
            key: Key::Character('D'),
        }
    }
}
impl Chord {
    pub fn validate(self) -> Result<(), String> {
        match self.key {
            Key::Character(c) if !(c.is_ascii_uppercase() || c.is_ascii_digit()) => {
                return Err("快捷键只接受大写字母、数字、功能键或导航键".into());
            }
            Key::Function(n) if !(1..=24).contains(&n) || n == 12 => {
                return Err("功能键应为 F1–F24；F12 保留给系统调试器".into());
            }
            _ => {}
        }
        if !(self.control
            || self.alt
            || self.shift
            || self.win
            || matches!(self.key, Key::Function(_)))
        {
            return Err("快捷键至少需要一个修饰键，或使用功能键".into());
        }
        if (!self.shift
            && !self.win
            && self.alt
            && !self.control
            && matches!(self.key, Key::Tab | Key::Escape | Key::Function(4)))
            || (!self.shift && !self.win && self.control && !self.alt && self.key == Key::Escape)
            || (self.control && self.alt && self.key == Key::Delete)
            || (self.win
                && !self.control
                && !self.alt
                && !self.shift
                && matches!(self.key, Key::Character('L' | 'U')))
        {
            return Err("该组合由系统使用，请选择其他快捷键".into());
        }
        Ok(())
    }
    pub fn label(self) -> String {
        let mut parts = Vec::new();
        for (enabled, name) in [
            (self.control, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ] {
            if enabled {
                parts.push(name.to_owned());
            }
        }
        parts.push(self.key.label());
        parts.join("+")
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShortcutAction {
    ToggleBoxes,
    ToggleEnabled,
    OpenSettings,
    SaveBackup,
}
impl ShortcutAction {
    pub const ALL: [Self; 4] = [
        Self::ToggleBoxes,
        Self::ToggleEnabled,
        Self::OpenSettings,
        Self::SaveBackup,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::ToggleBoxes => "显示／隐藏盒子",
            Self::ToggleEnabled => "启用／停用整理",
            Self::OpenSettings => "打开设置",
            Self::SaveBackup => "创建本地备份",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shortcuts {
    pub toggle_boxes: Option<Chord>,
    pub toggle_enabled: Option<Chord>,
    pub open_settings: Option<Chord>,
    pub save_backup: Option<Chord>,
}
impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            toggle_boxes: Some(Chord::default()),
            toggle_enabled: None,
            open_settings: None,
            save_backup: None,
        }
    }
}
impl Shortcuts {
    pub fn get(&self, action: ShortcutAction) -> Option<Chord> {
        match action {
            ShortcutAction::ToggleBoxes => self.toggle_boxes,
            ShortcutAction::ToggleEnabled => self.toggle_enabled,
            ShortcutAction::OpenSettings => self.open_settings,
            ShortcutAction::SaveBackup => self.save_backup,
        }
    }
    pub fn set(&mut self, action: ShortcutAction, chord: Option<Chord>) {
        match action {
            ShortcutAction::ToggleBoxes => self.toggle_boxes = chord,
            ShortcutAction::ToggleEnabled => self.toggle_enabled = chord,
            ShortcutAction::OpenSettings => self.open_settings = chord,
            ShortcutAction::SaveBackup => self.save_backup = chord,
        }
    }
    pub fn active(&self) -> impl Iterator<Item = (ShortcutAction, Chord)> + '_ {
        ShortcutAction::ALL
            .into_iter()
            .filter_map(|action| self.get(action).map(|chord| (action, chord)))
    }
    pub fn validate(&self) -> Result<(), String> {
        let mut assigned = BTreeMap::new();
        for (action, chord) in self.active() {
            chord.validate()?;
            if let Some(other) = assigned.insert(chord, action) {
                return Err(format!(
                    "{} 同时用于“{}”和“{}”",
                    chord.label(),
                    other.label(),
                    action.label()
                ));
            }
        }
        Ok(())
    }
}
