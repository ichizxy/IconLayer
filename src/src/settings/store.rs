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

pub(super) struct Store {
    root: PathBuf,
    current: Option<Preferences>,
}

fn preferences(bytes: &[u8]) -> AppResult<Preferences> {
    decode(std::str::from_utf8(bytes).map_err(|_| IO)?)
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
        self.current.as_ref()
    }

    pub(super) fn save(&mut self, next: &Preferences) -> AppResult<()> {
        if self.record() == Some(next) {
            return Ok(());
        }
        let bytes = encode(next)?;
        FILE.replace(&self.root, bytes.as_bytes(), self.record(), preferences)?;
        self.current = Some(next.clone());
        Ok(())
    }
}
