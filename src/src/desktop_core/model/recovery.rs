//! Two-slot layout journal. The host supplies stable observations, quarantines
//! damage only after recovery succeeds, and reports the result of publication.
use super::{LayoutRecord, codec};
use crate::AppResult;

pub const SLOT_COUNT: usize = 2;

fn slot(generation: u64) -> usize {
    // Generation one starts in A, then alternate without replacing the latest.
    usize::from(generation.is_multiple_of(2))
}

pub enum Slot<'a> {
    Missing,
    Data(&'a [u8]),
    Oversized(&'a [u8; codec::HEADER_LEN]),
}

pub struct Recovery {
    pub selected: Option<LayoutRecord>,
    pub damaged: [bool; SLOT_COUNT],
    pub journal: Journal,
}

pub struct Journal {
    generation: u64,
    // Only a clean, up-to-date record may suppress the next write.
    current: Option<LayoutRecord>,
}

pub fn recover(slots: [Slot<'_>; SLOT_COUNT]) -> AppResult<Recovery> {
    let mut generation = 0;
    let mut selected = None;
    let mut migrate = false;
    let mut damaged = [false; SLOT_COUNT];
    for (index, input) in slots.into_iter().enumerate() {
        let header = match input {
            Slot::Missing => continue,
            Slot::Data(bytes) => bytes,
            Slot::Oversized(header) => header.as_slice(),
        };
        let version = codec::version(header);
        if version.is_some_and(|v| v > codec::VERSION) {
            return Err("布局来自更新版本，已停止写入".into());
        }
        if let Slot::Data(bytes) = input
            && let Ok((candidate, record)) = codec::decode(bytes)
            && slot(candidate) == index
        {
            if candidate > generation {
                generation = candidate;
                selected = Some(record);
                migrate = version != Some(codec::VERSION);
            }
        } else {
            damaged[index] = true;
        }
    }
    let current = if migrate || damaged.contains(&true) {
        None
    } else {
        selected.clone()
    };
    Ok(Recovery {
        selected,
        damaged,
        journal: Journal {
            generation,
            current,
        },
    })
}

impl Journal {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn prepare<'a>(
        &'a mut self,
        record: &'a LayoutRecord,
    ) -> AppResult<Option<Publication<'a>>> {
        if self.current.as_ref() == Some(record) {
            return Ok(None);
        }
        let generation = self.generation.checked_add(1).ok_or("布局记录已满")?;
        Ok(Some(Publication {
            journal: self,
            generation,
            record,
            bytes: codec::encode(record, generation)?,
        }))
    }
}

/// Borrows the journal exclusively until finished or abandoned. A failed
/// publication leaves the same generation and repair obligation for retry.
pub struct Publication<'a> {
    journal: &'a mut Journal,
    generation: u64,
    record: &'a LayoutRecord,
    bytes: Vec<u8>,
}

impl Publication<'_> {
    pub fn slot(&self) -> usize {
        slot(self.generation)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Return the published bytes for the host's next external-change check.
    pub fn finish(self, published: AppResult<()>) -> AppResult<Vec<u8>> {
        published?;
        self.journal.current = Some(self.record.clone());
        self.journal.generation = self.generation;
        Ok(self.bytes)
    }
}

#[cfg(test)]
mod tests;
