//! Reading does not create a directory or file. A confirmed edit atomically
//! publishes one snapshot, provided nobody else has changed the base version.
use super::*;
use crate::{
    AppResult,
    session::personal,
    storage::{FixedFile, Slot},
};
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

const IO: &str = "无法读写收纳配置，未应用更改";
const FILE: FixedFile = FixedFile {
    slot: Slot::Shelf,
    limit: codec::LIMIT as u64,
    io: IO,
    invalid: codec::INVALID,
    conflict: "收纳配置已在其他窗口更改，请重新启动后再试",
};

pub(crate) struct Store {
    root: PathBuf,
    personal: bool,
    current: Option<Record>,
}

struct Record(Workspace);

impl PartialEq for Record {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_record(&other.0)
    }
}

fn read_record(bytes: &[u8]) -> AppResult<Record> {
    codec::decode(bytes).map(Record)
}

impl Store {
    /// Only the daily host may request the personal store.
    pub(crate) fn daily() -> AppResult<Self> {
        if !personal() {
            return Err("隔离会话不能访问个人收纳配置".into());
        }
        Self::open(crate::fixture::local_data()?, true)
    }

    #[cfg(test)]
    pub(crate) fn isolated(root: &Path) -> AppResult<Self> {
        if !crate::session::isolated()
            || root.file_name().is_none()
            || root.parent() != Some(crate::fixture::target()?.as_path())
        {
            return Err("需要独立的收纳测试目录".into());
        }
        Self::open(root.to_owned(), false)
    }

    fn open(root: PathBuf, personal: bool) -> AppResult<Self> {
        let current = FILE.load(&root, read_record)?;
        Ok(Self {
            root,
            personal,
            current,
        })
    }

    /// None means first run. Some(empty) is an explicit choice to have no panels.
    pub(crate) fn record(&self) -> Option<&Workspace> {
        self.current.as_ref().map(|record| &record.0)
    }

    pub(crate) fn save(&mut self, next: &Workspace) -> AppResult<()> {
        if self.personal && !personal() {
            return Err(IO.into());
        }
        if self.record().is_some_and(|prev| prev.same_record(next)) {
            return Ok(());
        }
        let bytes = codec::encode(next)?;
        FILE.replace(&self.root, &bytes, self.current.as_ref(), read_record)?;
        self.current = Some(Record(next.clone()));
        Ok(())
    }
}
