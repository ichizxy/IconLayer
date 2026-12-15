use super::{Slot::*, *};
use crate::model::View;

fn layout(visible: bool) -> LayoutRecord {
    LayoutRecord {
        view: View {
            visible,
            ..View::default()
        },
        rows: Vec::new(),
        focus: None,
    }
}

#[test]
fn empty_journal_alternates_and_reopens_on_the_newest_generation() -> AppResult<()> {
    let Recovery {
        selected,
        mut journal,
        damaged,
    } = recover([Missing, Missing])?;
    assert!(selected.is_none());
    assert_eq!(damaged, [false, false]);
    let mut slots = [None, None];
    for (generation, target) in [(1, 0), (2, 1), (3, 0)] {
        let record = layout(target == 0);
        let write = journal.prepare(&record)?.unwrap();
        assert_eq!(write.slot(), target);
        slots[target] = Some(write.finish(Ok(()))?);
        assert_eq!(journal.generation(), generation);
        let recovered = recover(slots.each_ref().map(|s| s.as_deref().map_or(Missing, Data)))?;
        assert_eq!(recovered.selected.as_ref(), Some(&record));
        assert_eq!(recovered.damaged, [false, false]);
        journal = recovered.journal;
        assert!(journal.prepare(&record)?.is_none());
    }
    Ok(())
}

#[test]
fn misplaced_newer_generation_is_damage_and_repair_survives_failed_publish() -> AppResult<()> {
    let record = layout(true);
    let valid = codec::encode(&record, 3)?;
    let misplaced = codec::encode(&layout(false), 5)?;
    let Recovery {
        mut journal,
        selected,
        damaged,
    } = recover([Data(&valid), Data(&misplaced)])?;
    assert_eq!(selected.as_ref(), Some(&record));
    assert_eq!(damaged, [false, true]);
    let first = journal.prepare(&record)?.unwrap();
    assert_eq!(first.slot(), 1);
    let failure = first.finish(Err("rejected".into())).unwrap_err();
    assert_eq!(failure, "rejected");
    assert_eq!(journal.generation(), 3);
    let retry = journal.prepare(&record)?.unwrap();
    assert_eq!(retry.slot(), 1);
    assert_eq!(retry.bytes(), codec::encode(&record, 4)?);
    retry.finish(Ok(()))?;
    assert_eq!(journal.generation(), 4);
    assert!(journal.prepare(&record)?.is_none());
    Ok(())
}

#[test]
fn only_the_selected_version_can_require_migration() -> AppResult<()> {
    // v1, generation one, no reservations and no focus.
    let mut legacy = b"ILYT\x01".to_vec();
    legacy.extend(1u64.to_le_bytes());
    legacy.extend(0u32.to_le_bytes());
    legacy.extend(0u32.to_le_bytes());
    legacy.extend(crc32fast::hash(&legacy).to_le_bytes());
    let record = layout(true);
    let mut recovered = recover([Data(&legacy), Missing])?;
    assert_eq!(recovered.selected.as_ref(), Some(&record));
    let migration = recovered.journal.prepare(&record)?.unwrap();
    assert_eq!(migration.slot(), 1);
    let current = migration.finish(Ok(()))?;
    assert_eq!(codec::version(&current), Some(codec::VERSION));
    let mut reopened = recover([Data(&legacy), Data(&current)])?;
    assert_eq!(reopened.journal.generation(), 2);
    assert!(reopened.journal.prepare(&record)?.is_none());
    Ok(())
}

#[test]
fn future_headers_block_all_quarantine_even_when_the_neighbor_is_damaged() {
    let mut header = *b"ILYT\0";
    header[codec::HEADER_LEN - 1] = codec::VERSION + 1;
    for slots in [
        [Oversized(&header), Data(b"damaged")],
        [Data(b"damaged"), Data(&header)],
    ] {
        assert_eq!(
            recover(slots).err().unwrap(),
            "布局来自更新版本，已停止写入"
        );
    }
}

#[test]
fn exhaustion_never_wraps_or_rejects_a_clean_noop() -> AppResult<()> {
    let record = layout(true);
    let latest = codec::encode(&record, u64::MAX)?;
    let mut journal = recover([Data(&latest), Missing])?.journal;
    assert!(journal.prepare(&record)?.is_none());
    assert_eq!(
        journal.prepare(&layout(false)).err().unwrap(),
        "布局记录已满"
    );
    assert_eq!(journal.generation(), u64::MAX);
    Ok(())
}
