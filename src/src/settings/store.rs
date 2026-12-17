//! One bounded settings file, separate from preview layouts. Opening a
//! desktop does not create anything; a save replaces only the version read.
use super::*;
pub(super) use crate::storage::personal;
use crate::storage::{FixedFile, Slot};
use desktop_settings::codec::{INVALID, LIMIT};
pub(super) use desktop_settings::codec::{decode, encode};
use std::path::PathBuf;

const IO: &str = "无法读写桌面设置，未应用更改";
const FILE: FixedFile = FixedFile {
    slot: Slot::Settings,
    limit: LIMIT,
    io: IO,
    invalid: INVALID,
    conflict: "桌面设置已在其他窗口更改，请重新启动后再试",
};

const BACKUP: FixedFile = FixedFile {
    slot: Slot::SettingsV1,
    conflict: "无法保留原设置，请先移走已有的 settings-v1.txt",
    ..FILE
};

#[derive(PartialEq)]
struct Record {
    prefs: Preferences,
    legacy: Option<Vec<u8>>,
}

pub(super) struct Store {
    root: PathBuf,
    current: Option<Record>,
}

fn preferences(bytes: &[u8]) -> AppResult<Record> {
    let text = std::str::from_utf8(bytes).map_err(|_| IO)?;
    Ok(Record {
        prefs: decode(text)?,
        legacy: (text.lines().next() == Some("IconLayer 1")).then(|| bytes.to_vec()),
    })
}

impl Store {
    pub(super) fn daily() -> AppResult<Self> {
        if !personal() {
            return Err(IO.into());
        }
        Self::open(crate::fixture::local_data().map_err(|_| IO)?)
    }

    pub(super) fn open(root: PathBuf) -> AppResult<Self> {
        let current = FILE.load(&root, preferences)?;
        Ok(Self { root, current })
    }

    pub(super) fn record(&self) -> Option<&Preferences> {
        self.current.as_ref().map(|r| &r.prefs)
    }

    pub(super) fn needs_migration(&self) -> bool {
        self.current.as_ref().is_some_and(|r| r.legacy.is_some())
    }

    pub(super) fn save(&mut self, next: &Preferences) -> AppResult<()> {
        if !self.needs_migration() && self.record() == Some(next) {
            return Ok(());
        }
        let bytes = encode(next)?;
        if let Some(legacy) = self.current.as_ref().and_then(|r| r.legacy.as_ref()) {
            // A failed rename can leave our exact backup behind. Neither
            // adopt a different backup nor overwrite it on retry.
            let same = |raw: &[u8]| Ok(raw == legacy);
            match BACKUP.load(&self.root, same)? {
                Some(true) => (),
                Some(false) => return Err(BACKUP.conflict.into()),
                None => BACKUP.replace(&self.root, legacy, None, same)?,
            }
        }
        FILE.replace(
            &self.root,
            bytes.as_bytes(),
            self.current.as_ref(),
            preferences,
        )?;
        self.current = Some(Record {
            prefs: next.clone(),
            legacy: None,
        });
        Ok(())
    }
}
