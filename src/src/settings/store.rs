//! One bounded settings file, separate from preview layouts. Opening a
//! desktop does not create anything; a save replaces only the version read.
use super::*;
pub(super) use crate::storage::personal;
use crate::storage::{FixedFile, Slot};
pub(super) use desktop_settings::codec::decode;
#[cfg(test)]
pub(super) use desktop_settings::codec::encode;
use desktop_settings::codec::encode_version;
use desktop_settings::codec::{INVALID, LIMIT};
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

const BACKUP_V2: FixedFile = FixedFile {
    slot: Slot::SettingsV2,
    conflict: "无法保留原设置，请先移走已有的 settings-v2.txt",
    ..FILE
};

#[derive(PartialEq)]
struct Record {
    prefs: Preferences,
    original: Vec<u8>,
}

pub(super) struct Store {
    root: PathBuf,
    current: Option<Record>,
}

fn preferences(bytes: &[u8]) -> AppResult<Record> {
    let text = std::str::from_utf8(bytes).map_err(|_| IO)?;
    Ok(Record {
        prefs: decode(text)?,
        original: bytes.to_vec(),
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
        self.current
            .as_ref()
            .is_some_and(|r| r.original.starts_with(b"IconLayer 1"))
    }

    pub(super) fn save(&mut self, next: &Preferences) -> AppResult<()> {
        if !self.needs_migration() && self.record() == Some(next) {
            return Ok(());
        }
        let original = self.current.as_ref().map(|r| r.original.as_slice());
        let bytes = encode_version(
            next,
            original.is_some_and(|b| b.starts_with(b"IconLayer 3")),
        )?;
        if let Some(legacy) = original
            && (self.needs_migration()
                || (legacy.starts_with(b"IconLayer 2") && bytes.starts_with("IconLayer 3")))
        {
            let backup = if self.needs_migration() {
                BACKUP
            } else {
                BACKUP_V2
            };
            // A failed rename can leave our exact backup behind. Neither
            // adopt a different backup nor overwrite it on retry.
            let same = |raw: &[u8]| Ok(raw == legacy);
            match backup.load(&self.root, same)? {
                Some(true) => (),
                Some(false) => return Err(backup.conflict.into()),
                None => backup.replace(&self.root, legacy, None, same)?,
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
            original: bytes.into_bytes(),
        });
        Ok(())
    }
}
