use super::*;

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
        };
        let payload = data.layout.len() + data.artwork.len() + data.shelf.len() + data.styles.len();
        let start = Instant::now();
        for i in 0..FILES {
            data.artwork[0] = i as u8;
            save(&root, &data, false)?;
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
            let path = dir.path.join(format!("{}.ila", item.id));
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
    }
}

fn bytes() -> Vec<u8> {
    let data = sample();
    let (mut file, parts) = codec::encode(&data, 1, false).unwrap();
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
    save(&root, &data, true)?;
    let old = list(&root)?.remove(0);
    data.panels = 3;
    prepare(&root, &data)?.discard();
    assert_eq!(list(&root)?.len(), 1);
    assert_eq!(load(&root, &old.id)?.panels, 2);
    drop(prepare(&root, &data)?);
    let both = list(&root)?;
    assert_eq!(both.len(), 2);
    assert!(both.iter().all(|item| item.backup));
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
        save(&root, &data, false)?;
        let manual = list(&root)?.remove(0);
        save(&root, &data, true)?;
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
                .find(|e| e.backup && e.panels == panels)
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
    save(&root, &data, false)?;
    save(&root, &data, false)?;
    let manual = list(&root)?;
    assert_eq!(manual.len(), 2);
    assert!(manual[0].id > manual[1].id);
    save(&root, &data, true)?;
    let old = list(&root)?.remove(0);
    assert!(old.backup);
    data.panels = 129;
    assert!(save(&root, &data, true).is_err());
    assert_eq!(load(&root, &old.id)?.panels, 2);
    data.panels = 3;
    save(&root, &data, true)?;
    assert!(load(&root, &old.id).is_err());
    let all = list(&root)?;
    assert_eq!(all.len(), 3);
    assert_eq!(load(&root, &all[0].id)?.panels, 3);
    assert_eq!(load(&root, &manual[0].id)?.panels, 2);
    for id in ["../backup", "..\\backup", "a:stream", "0000000000000000/"] {
        assert!(load(&root, id).is_err());
    }
    let dir = directory(&root, false)?.unwrap();
    fs::write(dir.path.join(format!("{}.ila", manual[1].id)), b"bad").unwrap();
    assert_eq!(list(&root)?.len(), 2);
    Ok(())
}
