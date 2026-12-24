use super::*;

#[test]
fn open_folder_creates_only_the_archive_directory_and_reuses_it() -> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("archive-folder")?;
    let path = root.join("IconLayer").join("archives");
    assert!(!path.exists());
    open_folder(&root, |folder| {
        assert_eq!(Path::new(&folder.source), path);
        assert!(path.is_dir());
        assert!(fs::read_dir(&path).unwrap().next().is_none());
        Ok(())
    })?;
    save(&root, &sample())?;
    open_folder(&root, |folder| {
        assert_eq!(Path::new(&folder.source), path);
        assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
        Ok(())
    })?;
    let blocked = fixture::fresh_dir("archive-folder-blocked")?;
    let parent = blocked.join("IconLayer");
    fs::create_dir(&parent).unwrap();
    fs::write(parent.join("archives"), b"not a folder").unwrap();
    assert!(open_folder(&blocked, |_| panic!("must not open a file")).is_err());
    Ok(())
}

// Synthetic, already-encoded section sizes; excludes desktop capture, host codecs and UI.
// cargo test --release archive_store_io -- --ignored --nocapture --test-threads=1
#[test]
#[ignore = "writes and syncs synthetic archives in isolated fixtures"]
fn archive_store_io() -> AppResult<()> {
    use std::io::Seek;
    use std::time::{Duration, Instant};

    crate::session::isolate();
    const FILES: usize = 4;
    for custom in [1, 64] {
        let root = fixture::fresh_dir("archive-store-io")?;
        let dir = directory(&root, true)?.unwrap();
        let mut seed = 42u32;
        let mut data = Snapshot {
            icons: 512,
            custom,
            panels: 8,
            layout: vec![1; 64 << 10],
            artwork: (0..custom * 32768)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect(),
            shelf: vec![3; 8192],
            styles: vec![4; 1024],
            ..Snapshot::default()
        };
        let payload = data.layout.len() + data.artwork.len() + data.shelf.len() + data.styles.len();
        let start = Instant::now();
        for i in 0..FILES {
            data.artwork[0] = i as u8;
            save(&root, &data)?;
        }
        let write = start.elapsed();
        let start = Instant::now();
        let items = list(&root)?;
        let listing = start.elapsed();
        assert_eq!(items.len(), FILES);

        let mut read = Duration::ZERO;
        let mut bytes = 0;
        let mut index_bytes = 0;
        for (i, item) in items.iter().rev().enumerate() {
            let start = Instant::now();
            let loaded = load(&root, &item.id)?;
            read += start.elapsed();
            data.artwork[0] = i as u8;
            assert_eq!((item.icons, item.custom, item.panels), (512, custom, 8));
            assert_eq!(
                (loaded.icons, loaded.custom, loaded.panels),
                (512, custom, 8)
            );
            assert_eq!(loaded.layout, data.layout);
            assert!(loaded.artwork == data.artwork);
            assert_eq!(loaded.shelf, data.shelf);
            assert_eq!(loaded.styles, data.styles);

            // Probe the same open path as list, outside the timed operations.
            let path = dir.path.join(format!("{}.ila", &item.id[..17]));
            let (mut file, _) = open(&path)?;
            let offset = file.stream_position().unwrap();
            assert_eq!(offset, 124);
            index_bytes += offset;
            bytes += file.metadata().unwrap().len();
            drop(file);
            fs::remove_file(path).unwrap();
        }
        assert_eq!(bytes, (payload * FILES) as u64 + index_bytes);
        eprintln!(
            "synthetic store totals: {FILES} files, {custom} × 32 KiB artwork/file, \
             {bytes} B on disk, {index_bytes} B index; save+sync {write:?}, \
             list {listing:?}, load after write {read:?}"
        );
    }
    Ok(())
}

fn sample() -> Snapshot {
    Snapshot {
        icons: 8,
        custom: 1,
        panels: 2,
        layout: vec![1],
        artwork: vec![2; 1 << 20],
        shelf: vec![3],
        styles: vec![4],
        ..Snapshot::default()
    }
}

fn noon(date: u16) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: 2028,
        wMonth: 1,
        wDay: date,
        wHour: 12,
        ..Default::default()
    }
}

fn automatic(root: &Path, date: u16, data: &Snapshot) -> AppResult<bool> {
    let time = noon(date);
    let Some(plan) = due(root, day(time)?)? else {
        return Ok(false);
    };
    save_daily(root, data, time, plan)?;
    Ok(true)
}

#[test]
fn archive_daily_ring_reuses_oldest_then_empty_and_never_overwrites_manual_or_recovery()
-> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("archive-rotation")?;
    let mut data = described();
    data.sizes = [
        0u32.to_le_bytes().as_slice(),
        &930u64.to_le_bytes(),
        &420u64.to_le_bytes(),
    ]
    .concat();
    save(&root, &data)?;
    save(&root, &data)?;
    prepare(&root, &data)?.commit();
    let other = list(&root)?;
    let mut ids = vec![];
    for date in 1..=7 {
        data.panels = date as usize;
        assert!(automatic(&root, date, &data)?);
        assert!(!automatic(&root, date, &data)?);
        let rows = list(&root)?;
        let current = &rows[0];
        ids.push(current.id.clone());
        assert_eq!(current.kind, ArchiveKind::Daily);
        assert_eq!(current.created, format!("2028-01-{date:02} 12:00:00"));
        assert_eq!(rows.len(), other.len() + usize::from(date.min(3)));
        for row in &other {
            assert_eq!(load(&root, &row.id)?.panels, 2);
        }
        for (i, id) in ids.iter().enumerate() {
            if ids.len() - i > 3 {
                assert!(load(&root, id).is_err());
                assert!(delete(&root, id).is_err());
            } else {
                let restored = load(&root, id)?;
                assert_eq!(restored.panels, i + 1);
                assert_eq!(restored.loose, data.loose);
                assert_eq!(restored.sizes, data.sizes);
                assert_eq!(restored.artwork, data.artwork);
            }
        }
    }
    let dir = directory(&root, false)?.unwrap();
    assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 6);
    delete(&root, &ids[6])?;
    assert!(!automatic(&root, 7, &data)?);
    assert!(delete(&root, &ids[6]).is_err());
    assert_eq!(list(&root)?.len(), 5);
    assert!(automatic(&root, 12, &data)?);
    assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 6);
    assert_eq!(load(&root, &ids[4])?.panels, 5);
    assert_eq!(load(&root, &ids[5])?.panels, 6);
    for row in other {
        delete(&root, &row.id)?;
        assert!(load(&root, &row.id).is_err());
        assert!(delete(&root, &row.id).is_err());
    }
    assert_eq!(list(&root)?.len(), 3);
    Ok(())
}

#[test]
fn archive_daily_rejects_replaced_targets_and_rolls_back_blocked_rotation() -> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("archive-daily-blocked")?;
    let mut data = described();
    for date in 1..=3 {
        assert!(automatic(&root, date, &data)?);
    }
    let dir = directory(&root, false)?.unwrap();
    let old = list(&root)?.pop().unwrap();
    let first = dir.path.join("daily-1.ila");
    let prior = first.with_extension("prior");
    let original = fs::read(&first).unwrap();
    data.panels = 129;
    assert!(automatic(&root, 4, &data).is_err());
    assert_eq!(load(&root, &old.id)?.panels, 2);
    data.panels = 4;
    let locked = reader(&first, false)?.unwrap();
    assert!(automatic(&root, 4, &data).is_err());
    assert!(delete(&root, &old.id).is_err());
    drop(locked);
    let plan = due(&root, day(noon(4))?)?.unwrap();
    // Replace even the same name, header and bytes with another actual file.
    fs::rename(&first, dir.path.join("saved")).unwrap();
    fs::write(&first, &original).unwrap();
    assert!(save_daily(&root, &data, noon(4), plan).is_err());
    assert!(delete(&root, &old.id).is_err());
    assert!(load(&root, &old.id).is_err());
    assert_eq!(fs::read(&first).unwrap(), original);
    fs::rename(&first, &prior).unwrap(); // Simulate a crash between the two exclusive renames.
    let live = list(&root)?.pop().unwrap();
    assert_eq!(load(&root, &live.id)?.panels, 2);
    assert!(automatic(&root, 4, &data)?);
    assert_eq!(list(&root)?.len(), 3);
    assert_eq!(list(&root)?[0].panels, 4);
    assert!(!prior.exists());
    Ok(())
}

#[test]
fn archive_daily_interrupted_publication_cannot_resurrect_or_block_a_slot() -> AppResult<()> {
    crate::session::isolate();
    let data = sample();
    for delete_first in [true, false] {
        let root = fixture::fresh_dir("archive-daily-postpublish")?;
        for date in 1..=3 {
            assert!(automatic(&root, date, &data)?);
        }
        let dir = directory(&root, false)?.unwrap();
        let first = dir.path.join("daily-1.ila");
        let prior = first.with_extension("prior");
        let old = fs::read(&first).unwrap();
        assert!(automatic(&root, 4, &data)?);
        fs::write(&prior, old).unwrap(); // Crash after new release, before retiring the prior.
        assert_eq!(list(&root)?.len(), 3);
        if delete_first {
            delete(&root, &list(&root)?[0].id)?;
            assert_eq!(list(&root)?.len(), 2);
            assert!(!first.exists() && !prior.exists());
            assert!(!automatic(&root, 4, &data)?);
            let marker = first.with_extension("day");
            let old_day = fs::read(&marker).unwrap();
            assert!(automatic(&root, 5, &data)?);
            fs::write(&marker, old_day).unwrap(); // Reuse committed but old marker survived.
            delete(&root, &list(&root)?[0].id)?;
            assert!(!first.exists());
            assert!(!automatic(&root, 5, &data)?);
            assert!(automatic(&root, 6, &data)?);
        } else {
            for date in 5..=7 {
                assert!(automatic(&root, date, &data)?);
            }
            assert!(!prior.exists());
            assert_eq!(list(&root)?.last().unwrap().created, "2028-01-05 12:00:00");
        }
        assert_eq!(list(&root)?.len(), 3);
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 3);
    }
    Ok(())
}

#[test]
fn archive_daily_isolates_bad_slots_but_never_duplicates_a_locked_day() -> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("archive-bad-daily")?;
    let data = sample();
    let dir = directory(&root, true)?.unwrap();
    let broken = dir.path.join("daily-1.ila");
    fs::write(&broken, b"unknown").unwrap();
    assert!(automatic(&root, 1, &data)?);
    let second = dir.path.join("daily-2.ila");
    let exclusive = File::options()
        .read(true)
        .share_mode(0)
        .open(&second)
        .unwrap();
    assert!(automatic(&root, 1, &data).is_err());
    drop(exclusive);
    assert!(!automatic(&root, 1, &data)?);
    assert_eq!(list(&root)?.len(), 1);
    let prior = second.with_extension("prior");
    fs::write(&prior, b"unrelated").unwrap();
    assert!(automatic(&root, 2, &data)?);
    assert!(automatic(&root, 3, &data)?);
    assert_eq!(fs::read(&prior).unwrap(), b"unrelated");
    assert_eq!(fs::read(&broken).unwrap(), b"unknown");
    let rows = list(&root)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].created, "2028-01-03 12:00:00");
    assert_eq!(rows[1].created, "2028-01-01 12:00:00");
    assert!(delete(&root, &rows[1].id).is_err());
    assert_eq!(fs::read(&prior).unwrap(), b"unrelated");
    Ok(())
}

#[test]
fn archive_delete_rejects_untrusted_ids_aliases_corruption_and_stale_backup() -> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("archive-safe-delete")?;
    let data = sample();
    save(&root, &data)?;
    let manual = list(&root)?.remove(0);
    let dir = directory(&root, false)?.unwrap();
    let path = dir.path.join(format!("{}.ila", &manual.id[..17]));
    for id in [
        "../backup",
        "a:stream",
        "0000000000000000m-../other",
        "bad",
        &manual.id[..17],
    ] {
        assert!(delete(&root, id).is_err());
    }
    let alias = dir.path.join("linked");
    fs::hard_link(&path, &alias).unwrap();
    assert!(delete(&root, &manual.id).is_err());
    assert!(path.exists() && alias.exists());
    fs::remove_file(&alias).unwrap();
    let mut damaged = fs::read(&path).unwrap();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&path, &damaged).unwrap();
    let damaged_id = list(&root)?.remove(0).id;
    assert!(delete(&root, &damaged_id).is_err());
    assert_eq!(fs::read(&path).unwrap(), damaged);
    prepare(&root, &data)?.commit();
    let backup = list(&root)?.remove(0);
    prepare(&root, &data)?.commit();
    assert!(delete(&root, &backup.id).is_err());
    assert!(load(&root, &list(&root)?[0].id).is_ok());
    Ok(())
}

fn bytes() -> Vec<u8> {
    let data = sample();
    let (mut file, parts) = codec::encode(&data, 1, ArchiveKind::Manual, now()).unwrap();
    for p in parts {
        file.extend(p);
    }
    file
}

fn decode(mut file: &[u8]) -> AppResult<Snapshot> {
    let size = file.len() as u64;
    codec::index(&mut file, size)?.read(&mut file)
}

fn sign(file: &mut [u8], end: usize) {
    let hash = crc32fast::hash(&file[..end]);
    file[end..end + 4].copy_from_slice(&hash.to_le_bytes());
}

#[test]
fn listing_only_needs_124_bytes_and_payload_has_no_extra_copy_on_disk() {
    let file = bytes();
    let mut header = &file[..124];
    let index = codec::index(&mut header, file.len() as u64).unwrap();
    assert!(header.is_empty());
    assert_eq!(
        (index.info.icons, index.info.custom, index.info.panels),
        (8, 1, 2)
    );
    assert_eq!(file.len(), 124 + 3 + (1 << 20));
    assert_eq!(decode(&file).unwrap().artwork, sample().artwork);
}

fn described() -> Snapshot {
    Snapshot {
        display: [1u32, 2560, 1440, 144, 1920, 1080, 96]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect(),
        loose: [b"\x02\0\0\0\x01\0\x30\0\x05\0a.txt\x04\0" as &[u8], b"2txt"].concat(),
        ..sample()
    }
}

#[test]
fn archive_listing_seeks_to_display_without_reading_art_or_names() -> AppResult<()> {
    use std::io::{Cursor, Read, Seek, SeekFrom};
    struct Meter(Cursor<Vec<u8>>, usize);
    impl Read for Meter {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(buf)?;
            self.1 += n;
            Ok(n)
        }
    }
    impl Seek for Meter {
        fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
            self.0.seek(from)
        }
    }
    for data in [sample(), described()] {
        let (mut file, parts) = codec::encode(&data, 1, ArchiveKind::Manual, now())?;
        let index_len = file.len();
        for part in parts {
            file.extend(part);
        }
        let len = file.len() as u64;
        let mut meter = Meter(Cursor::new(file), 0);
        let info = codec::index(&mut meter, len)?.summary(&mut meter)?;
        assert_eq!(meter.1, index_len + data.display.len());
        if let Some(display) = info.display {
            assert_eq!(meter.1, 164 + 28);
            assert_eq!((display.loose, display.screens.len()), (1, 2));
            assert_eq!(display.screens[1].height, 1080);
        } else {
            assert_eq!(meter.1, 124);
        }
    }
    Ok(())
}

#[test]
fn archive_invalid_display_and_loose_entries_cannot_retire_a_backup() -> AppResult<()> {
    crate::session::isolate();
    for (part, offset, byte) in [(4, 0, 0), (4, 12, 0), (5, 0, 8), (5, 4, 2), (5, 10, 0xff)] {
        let root = fixture::fresh_dir("archive-bad-details")?;
        let data = described();
        prepare(&root, &data)?.commit();
        let path = directory(&root, false)?.unwrap().path.join(BACKUP);
        let old = list(&root)?.remove(0);
        let mut bytes = fs::read(&path).unwrap();
        let row = 40 + 20 * part;
        let start = u32::from_le_bytes(bytes[row + 8..row + 12].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(bytes[row + 12..row + 16].try_into().unwrap()) as usize;
        bytes[start + offset] = byte;
        assert!(decode(&bytes).is_err());
        // Even with both CRCs updated the malformed content must be rejected.
        let crc = crc32fast::hash(&bytes[start..start + len]);
        bytes[row + 16..row + 20].copy_from_slice(&crc.to_le_bytes());
        sign(&mut bytes, 160);
        fs::write(&path, &bytes).unwrap();
        assert!(load(&root, &old.id).is_err());
        prepare(&root, &data)?.commit();
        assert!(fs::read(&path).unwrap() == bytes);
        let fresh = list(&root)?
            .into_iter()
            .find(|entry| entry.id != old.id)
            .unwrap();
        assert!(fresh.kind == ArchiveKind::Recovery);
        assert_eq!(load(&root, &fresh.id)?.loose, data.loose);
    }
    Ok(())
}

#[test]
fn damaged_or_ambiguous_containers_fail() {
    let mut file = bytes();
    for n in [0, 39, 123, 124, file.len() - 1] {
        assert!(decode(&file[..n]).is_err());
    }
    file[12] ^= 1;
    assert!(decode(&file).is_err());
    file[12] ^= 1;
    file[126] ^= 1;
    assert!(decode(&file).is_err());
    file[126] ^= 1;
    for (pos, value) in [
        (60, *b"LAYO"),
        (68, 124u32.to_le_bytes()),
        (52, u32::MAX.to_le_bytes()),
        (12, 100_001u32.to_le_bytes()),
        (44, [2, 0, 1, 0]),
        (6, [65, 0, 0, 0]),
    ] {
        let mut bad = file.clone();
        bad[pos..pos + 4].copy_from_slice(&value);
        sign(&mut bad, 120);
        assert!(decode(&bad).is_err());
    }
    file.push(0);
    assert!(decode(&file).is_err());
}

#[test]
fn unknown_parts_must_be_optional_and_checked() {
    let mut file = bytes();
    file[6] = 5;
    for pos in [48, 68, 88, 108] {
        file[pos] += 20;
    }
    let mut row = b"NEXT\x01\0\0\0".to_vec();
    row.extend((file.len() as u32 + 20).to_le_bytes());
    row.extend(3u32.to_le_bytes());
    row.extend(crc32fast::hash(b"ext").to_le_bytes());
    file.splice(120..120, row);
    file.extend(b"ext");
    sign(&mut file, 140);
    assert_eq!(decode(&file).unwrap().styles, [4]);
    *file.last_mut().unwrap() ^= 1;
    assert!(decode(&file).is_err());
    *file.last_mut().unwrap() ^= 1;
    file[126] = 1;
    sign(&mut file, 140);
    assert!(decode(&file).is_err());
}

#[test]
fn archive_recovery_preserves_old_id_on_abort_and_both_points_on_interruption() -> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("archive-recovery")?;
    let mut data = sample();
    prepare(&root, &data)?.commit();
    let old = list(&root)?.remove(0);
    data.panels = 3;
    prepare(&root, &data)?.discard();
    assert_eq!(list(&root)?.len(), 1);
    assert_eq!(load(&root, &old.id)?.panels, 2);
    drop(prepare(&root, &data)?);
    let both = list(&root)?;
    assert_eq!(both.len(), 2);
    assert!(both.iter().all(|item| item.kind == ArchiveKind::Recovery));
    assert_eq!(load(&root, &both[0].id)?.panels, 3);
    assert_eq!(load(&root, &old.id)?.panels, 2);
    Ok(())
}

#[test]
fn archive_damaged_or_unknown_slot_does_not_block_or_accumulate_recovery_points() -> AppResult<()> {
    crate::session::isolate();
    for damage in [0, 4, 125] {
        let root = fixture::fresh_dir("archive-broken-slot")?;
        let mut data = sample();
        save(&root, &data)?;
        let manual = list(&root)?.remove(0);
        prepare(&root, &data)?.commit();
        let path = directory(&root, false)?.unwrap().path.join(BACKUP);
        let mut broken = fs::read(&path).unwrap();
        broken[damage] ^= 7;
        fs::write(&path, &broken).unwrap();
        let mut old = None;
        for panels in 3..6 {
            data.panels = panels;
            prepare(&root, &data)?.commit();
            assert!(fs::read(&path).unwrap() == broken);
            assert_eq!(load(&root, &manual.id)?.panels, 2);
            let entry = list(&root)?
                .into_iter()
                .find(|e| e.kind == ArchiveKind::Recovery && e.panels == panels)
                .unwrap();
            assert_eq!(load(&root, &entry.id)?.panels, panels);
            if let Some(id) = old.replace(entry.id) {
                assert!(load(&root, &id).is_err());
            }
        }
    }
    Ok(())
}

#[test]
fn manual_saves_survive_failed_and_successful_backup_rollover() -> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("archive-store")?;
    assert!(list(&root)?.is_empty());
    assert!(load(&root, "0000000000000001m").is_err());
    assert!(!root.join("IconLayer").exists());
    let mut data = sample();
    save(&root, &data)?;
    save(&root, &data)?;
    let manual = list(&root)?;
    assert_eq!(manual.len(), 2);
    assert!(manual[0].id > manual[1].id);
    prepare(&root, &data)?.commit();
    let old = list(&root)?.remove(0);
    assert!(old.kind == ArchiveKind::Recovery);
    data.panels = 129;
    assert!(prepare(&root, &data).is_err());
    assert_eq!(load(&root, &old.id)?.panels, 2);
    data.panels = 3;
    prepare(&root, &data)?.commit();
    assert!(load(&root, &old.id).is_err());
    let all = list(&root)?;
    assert_eq!(all.len(), 3);
    assert_eq!(load(&root, &all[0].id)?.panels, 3);
    assert_eq!(load(&root, &manual[0].id)?.panels, 2);
    for id in ["../backup", "..\\backup", "a:stream", "0000000000000000/"] {
        assert!(load(&root, id).is_err());
    }
    let dir = directory(&root, false)?.unwrap();
    fs::write(
        dir.path.join(format!("{}.ila", &manual[1].id[..17])),
        b"bad",
    )
    .unwrap();
    assert_eq!(list(&root)?.len(), 2);
    Ok(())
}
