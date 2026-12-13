//! Per-user choices, with optional CLI overrides scoped to one session.
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use windows::Win32::UI::Shell::FOLDERID_LocalAppData;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BadgeMode {
    #[default]
    System,
    Hide,
    Show,
}

impl std::str::FromStr for BadgeMode {
    type Err = &'static str;
    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "system" => Ok(Self::System),
            "hide" => Ok(Self::Hide),
            "show" => Ok(Self::Show),
            _ => Err("角标模式应为 system、hide 或 show"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Appearances {
    pub arrow: BadgeMode,
    pub shield: BadgeMode,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Overrides {
    pub arrow: Option<BadgeMode>,
    pub shield: Option<BadgeMode>,
}

impl Overrides {
    pub(crate) fn for_fixture(self) -> Appearances {
        Choices::new(Preferences::default(), self).appearance()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Control {
    All,
    Arrow,
    Shield,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Off,
    On,
    Mixed,
}

impl Appearances {
    pub(crate) fn mark(self, control: Control) -> Mark {
        let arrow = self.arrow != BadgeMode::Hide;
        let shield = self.shield != BadgeMode::Hide;
        match control {
            Control::All if arrow != shield => Mark::Mixed,
            Control::All | Control::Arrow if arrow => Mark::On,
            Control::Shield if shield => Mark::On,
            _ => Mark::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
struct Preferences {
    shortcut_arrow: bool,
    admin_shield: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            shortcut_arrow: true,
            admin_shield: true,
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Settings {
    icon_badges: Preferences,
}

pub(crate) fn user_directory() -> Result<PathBuf> {
    Ok(crate::desktop::known_folder_path(&FOLDERID_LocalAppData)?.join("DesktopDrawing"))
}

pub(crate) struct Store {
    path: PathBuf,
    legacy: Option<PathBuf>,
}

impl Store {
    pub(crate) fn for_user() -> Result<Self> {
        Ok(Self::in_directory(&user_directory()?))
    }

    fn in_directory(directory: &Path) -> Self {
        Self {
            path: directory.join("desktop-settings.json"),
            legacy: Some(directory.join("settings.json")),
        }
    }

    #[cfg(test)]
    pub(crate) fn isolated(path: PathBuf) -> Self {
        Self { path, legacy: None }
    }

    fn read(path: &Path) -> Result<Option<Preferences>> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Settings>(&bytes)
                .map(|settings| Some(settings.icon_badges))
                .map_err(|error| format!("读取设置 {}：{error}", path.display()).into()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("读取设置 {}：{error}", path.display()).into()),
        }
    }

    pub(crate) fn load(&self, overrides: Overrides) -> Result<Choices> {
        let prefs = match Self::read(&self.path)? {
            Some(prefs) => prefs,
            None => self
                .legacy
                .as_deref()
                .map(Self::read)
                .transpose()?
                .flatten()
                .unwrap_or_default(),
        };
        Ok(Choices::new(prefs, overrides))
    }

    pub(crate) fn save_change(&self, before: Choices, after: Choices) -> Result<()> {
        if before.prefs == after.prefs {
            return Ok(());
        }
        self.write(after.prefs)
            .map_err(|error| format!("无法保存设置 {}：{error}", self.path.display()).into())
    }

    fn write(&self, icon_badges: Preferences) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&Settings { icon_badges })?;
        let directory = self.path.parent().ok_or("设置目录不存在")?;
        fs::create_dir_all(directory)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temporary = loop {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = directory.join(format!("settings-{}-{sequence}.tmp", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => break (path, file),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        };
        let (path, mut file) = temporary;
        let written = file.write_all(&bytes).and_then(|()| file.sync_all());
        drop(file);
        // Same-directory rename replaces the file in one operation; errors
        // keep the previous complete file and leave the running choices alone.
        let committed = written.and_then(|()| fs::rename(&path, &self.path));
        if committed.is_err() {
            let _ = fs::remove_file(&path);
        }
        Ok(committed?)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Choices {
    prefs: Preferences,
    overrides: Overrides,
}

impl Choices {
    fn new(prefs: Preferences, overrides: Overrides) -> Self {
        Self { prefs, overrides }
    }

    pub(crate) fn appearance(self) -> Appearances {
        let mode = |enabled| {
            if enabled {
                BadgeMode::System
            } else {
                BadgeMode::Hide
            }
        };
        Appearances {
            arrow: self
                .overrides
                .arrow
                .unwrap_or_else(|| mode(self.prefs.shortcut_arrow)),
            shield: self
                .overrides
                .shield
                .unwrap_or_else(|| mode(self.prefs.admin_shield)),
        }
    }

    pub(crate) fn toggled(mut self, control: Control) -> Self {
        let appearance = self.appearance();
        let target = appearance.mark(control) != Mark::On;
        if control != Control::Shield {
            self.prefs.shortcut_arrow = target;
            if (appearance.arrow != BadgeMode::Hide) != target {
                self.overrides.arrow = None;
            }
        }
        if control != Control::Arrow {
            self.prefs.admin_shield = target;
            if (appearance.shield != BadgeMode::Hide) != target {
                self.overrides.shield = None;
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_preferences_seed_the_new_file_without_changing_the_old_file() -> Result<()> {
        let fixture = crate::fixture::Fixture::standalone()?;
        let store = Store::in_directory(&fixture.root);
        let old = store.legacy.as_ref().unwrap();
        let previous = br#"{"icon_badges":{"shortcut_arrow":false,"admin_shield":true}}"#;
        fs::write(old, previous)?;

        let inherited = store.load(Overrides::default())?;
        assert_eq!(inherited.appearance().arrow, BadgeMode::Hide);
        assert_eq!(inherited.appearance().shield, BadgeMode::System);
        let changed = inherited.toggled(Control::Shield);
        store.save_change(inherited, changed)?;
        assert_eq!(store.load(Overrides::default())?.prefs, changed.prefs);
        assert_eq!(fs::read(old)?, previous);
        Ok(())
    }

    #[test]
    fn children_stay_independent_and_mixed_click_enables_both() {
        use Control::*;
        use Mark::*;
        let mut c = Choices::new(Preferences::default(), Overrides::default());
        let marks = |c: Choices| [All, Arrow, Shield].map(|button| c.appearance().mark(button));
        assert_eq!(marks(c), [On, On, On]);
        c = c.toggled(All);
        assert_eq!(marks(c), [Off, Off, Off]);
        c = c.toggled(Shield);
        assert_eq!(marks(c), [Mixed, Off, On]);
        c = c.toggled(All);
        assert_eq!(marks(c), [On, On, On]);
        c = c.toggled(Shield);
        assert_eq!(marks(c), [Mixed, On, Off]);
        c = c.toggled(Arrow);
        assert_eq!(marks(c), [Off, Off, Off]);
    }

    #[test]
    fn cli_does_not_change_saved_values_and_untouched_show_stays_forced() {
        use BadgeMode::*;
        let c = Choices::new(
            Preferences {
                shortcut_arrow: false,
                admin_shield: false,
            },
            Overrides {
                arrow: Some(Show),
                shield: None,
            },
        );
        let next = c.toggled(Control::Shield);
        assert_eq!(
            next.appearance(),
            Appearances {
                arrow: Show,
                shield: System
            }
        );
        assert_eq!(
            next.prefs,
            Preferences {
                shortcut_arrow: false,
                admin_shield: true
            }
        );
        assert_eq!(c.toggled(Control::All).prefs, Preferences::default());
        let next = next.toggled(Control::Arrow);
        assert_eq!(next.appearance().arrow, Hide);
        assert_eq!(next.toggled(Control::Arrow).appearance().arrow, System);
    }
}
