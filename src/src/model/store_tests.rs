use super::*;
use crate::model::codec::{VERSION, decode, encode, version};

fn workspace() -> PathBuf {
    let root = option_env!("CARGO_MANIFEST_DIR")
        .map(|p| Path::new(p).parent().unwrap().to_owned())
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let dir = root.join("target").join(unique("layout-model"));
    fs::create_dir(&dir).unwrap();
    println!(
        "layout_model_fixture={}",
        dir.file_name().unwrap().to_string_lossy()
    );
    dir
}
// Independent legacy and customized records: test the published byte
// format without exposing mutable reservation state from the model.
fn fixture(col: i32, custom: bool) -> Vec<u8> {
    let mut bytes = b"ILYT".to_vec();
    bytes.push(if custom { 2 } else { 1 });
    bytes.extend(1u64.to_le_bytes());
    if custom {
        bytes.extend([0, 0, 4]); // small, hidden/free, sorted by modification
    }
    bytes.extend(1u32.to_le_bytes()); // one reservation
    bytes.extend(0u32.to_le_bytes()); // focused
    for field in [&[1, 2, 3][..], &[0xff, 0xdc], "副屏 B".as_bytes()] {
        bytes.extend((field.len() as u16).to_le_bytes());
        bytes.extend(field);
    }
    for value in [-1000, -200, 0, 600, col, 1, 144] {
        bytes.extend(value.to_le_bytes());
    }
    if custom {
        for value in [96i32, -34, 12] {
            bytes.extend(value.to_le_bytes());
        }
    }
    bytes.extend(crc32fast::hash(&bytes).to_le_bytes());
    bytes
}

fn sample(col: i32) -> LayoutRecord {
    decode(&fixture(col, false)).unwrap().1
}

#[test]
fn writer_exclusion_atomic_rollover_and_corrupt_slot_recovery() {
    let dir = workspace();
    let (mut s, first) = LayoutStore::open(&dir).unwrap();
    assert!(first.is_none() && s.generation() == 0);
    assert!(LayoutStore::open(&dir).is_err());
    let state = decode(&fixture(1, true)).unwrap().1;
    s.save(&sample(0)).unwrap();
    s.save(&state).unwrap();
    s.save(&state).unwrap();
    assert_eq!(s.generation(), 2);
    s.save(&sample(3)).unwrap();
    assert_eq!(s.generation(), 3);
    drop(s);
    let active = dir.join(SLOTS[0]);
    let mut data = fs::read(&active).unwrap();
    data[16] ^= 0x80;
    fs::write(&active, &data).unwrap();
    let (mut s, recovered) = LayoutStore::open(&dir).unwrap();
    assert_eq!(recovered, Some(state.clone()));
    assert_eq!(s.generation(), 2);
    assert!(!active.exists());
    assert!(fs::read_dir(&dir).unwrap().flatten().any(|e| {
        e.file_name().to_string_lossy().starts_with("layout-a.bad-")
            && fs::read(e.path()).unwrap() == data
    }));
    s.save(&state).unwrap();
    drop(s);
    let (s, latest) = LayoutStore::open(&dir).unwrap();
    assert_eq!(s.generation(), 3);
    assert_eq!(latest, Some(state));
}

#[test]
fn unpublished_or_conflicting_save_leaves_prior_record_and_external_data() {
    let dir = workspace();
    let (mut s, _) = LayoutStore::open(&dir).unwrap();
    s.save(&sample(3)).unwrap();
    let mut interrupted = encode(&sample(4), 2).unwrap();
    interrupted.truncate(interrupted.len() / 2);
    fs::write(dir.join(".pending-interrupted"), &interrupted).unwrap();
    drop(s);
    let (mut s, recovered) = LayoutStore::open(&dir).unwrap();
    assert_eq!(recovered, Some(sample(3)));
    let foreign = dir.join(SLOTS[1]);
    fs::write(&foreign, b"concurrent replacement").unwrap();
    let conflict = "布局记录已在外部改变，已停止写入";
    assert_eq!(s.save(&sample(4)).unwrap_err(), conflict);
    assert_eq!(s.generation(), 1);
    assert_eq!(fs::read(&foreign).unwrap(), b"concurrent replacement");
    let pending = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".pending-")
        })
        .collect::<Vec<_>>();
    assert_eq!(pending, [dir.join(".pending-interrupted")]);
    assert_eq!(fs::read(&pending[0]).unwrap(), interrupted);
    assert_eq!(
        decode(&fs::read(dir.join(SLOTS[0])).unwrap()).unwrap(),
        (1, sample(3))
    );
    // Also detect an external change to the non-target slot. Restoring
    // the expected pair must let this same writer retry generation two.
    fs::rename(&foreign, dir.join("external")).unwrap();
    let active = dir.join(SLOTS[0]);
    let backup = dir.join("backup");
    fs::rename(&active, &backup).unwrap();
    assert_eq!(s.save(&sample(4)).unwrap_err(), conflict);
    assert!(!foreign.exists());
    fs::rename(&backup, &active).unwrap();
    s.save(&sample(4)).unwrap();
    assert_eq!(s.generation(), 2);
    assert_eq!(decode(&fs::read(foreign).unwrap()).unwrap(), (2, sample(4)));
    assert_eq!(decode(&fs::read(active).unwrap()).unwrap(), (1, sample(3)));
}

#[test]
fn a_staged_write_only_owns_its_new_file_even_when_commit_fails() {
    let dir = workspace();
    let stage = dir.join(".pending-owned");
    let slot = dir.join(SLOTS[0]);
    fs::write(&slot, b"other writer").unwrap();
    let pending = pending::Pending::write(&stage, b"ours").unwrap();
    assert!(fs::rename(&stage, dir.join("substitute")).is_err());
    assert!(pending.publish(&slot, false).is_err());
    assert!(!stage.exists());
    assert_eq!(fs::read(&slot).unwrap(), b"other writer");
    fs::write(&stage, b"preexisting").unwrap();
    assert!(pending::Pending::write(&stage, b"ours").is_err());
    assert_eq!(fs::read(&stage).unwrap(), b"preexisting");
}

#[test]
fn migrate_aligned_v1_without_clobbering_future_or_old_records() {
    let dir = workspace();
    let legacy = fixture(4, false);
    fs::write(dir.join(SLOTS[0]), &legacy).unwrap();
    let (mut s, old) = LayoutStore::open(&dir).unwrap();
    assert_eq!(old, Some(sample(4)));
    s.save(old.as_ref().unwrap()).unwrap();
    assert_eq!(s.generation(), 2);
    assert_eq!(fs::read(dir.join(SLOTS[0])).unwrap(), legacy);
    assert_eq!(
        version(&fs::read(dir.join(SLOTS[1])).unwrap()),
        Some(VERSION)
    );
    drop(s);
    let mut future = b"ILYT".to_vec();
    future.push(VERSION + 1);
    future.extend(b"unknown future format");
    fs::write(dir.join(SLOTS[1]), &future).unwrap();
    fs::write(dir.join(SLOTS[0]), b"invalid old").unwrap();
    assert_eq!(
        LayoutStore::open(&dir).err().unwrap(),
        "布局来自更新版本，已停止写入"
    );
    assert_eq!(fs::read(dir.join(SLOTS[1])).unwrap(), future);
    assert_eq!(fs::read(dir.join(SLOTS[0])).unwrap(), b"invalid old");
}

#[test]
fn oversized_garbage_is_quarantined_without_hiding_a_valid_neighbor() {
    let dir = workspace();
    let a = dir.join(SLOTS[0]);
    let b = dir.join(SLOTS[1]);
    let good = encode(&sample(3), 1).unwrap();
    fs::write(&a, &good).unwrap();
    File::create_new(&b)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    let (mut store, record) = LayoutStore::open(&dir).unwrap();
    assert_eq!(record, Some(sample(3)));
    assert_eq!(store.generation(), 1);
    assert!(!b.exists());
    let bad = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("layout-b.bad-"))
        .unwrap();
    assert_eq!(bad.metadata().unwrap().len(), MAX_BYTES as u64 + 1);
    store.save(&sample(4)).unwrap();
    assert_eq!(fs::read(a).unwrap(), good);
    assert_eq!(decode(&fs::read(b).unwrap()).unwrap(), (2, sample(4)));
}

#[test]
fn an_oversized_v2_slot_cannot_hide_a_valid_neighbor_or_authorize_a_future_rewrite() {
    let dir = workspace();
    let a = dir.join(SLOTS[0]);
    let b = dir.join(SLOTS[1]);
    fs::write(&a, encode(&sample(3), 1).unwrap()).unwrap();
    fs::write(&b, encode(&sample(2), 2).unwrap()).unwrap();
    File::options()
        .write(true)
        .open(&b)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    let (s, record) = LayoutStore::open(&dir).unwrap();
    assert_eq!(s.generation(), 1);
    assert_eq!(record, Some(sample(3)));
    assert!(!b.exists());
    drop(s);
    let mut future = b"ILYT".to_vec();
    future.push(VERSION + 1);
    fs::write(&b, future).unwrap();
    File::options()
        .write(true)
        .open(&b)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(
        LayoutStore::open(&dir).err().unwrap(),
        "布局来自更新版本，已停止写入"
    );
    assert_eq!(fs::metadata(&b).unwrap().len(), MAX_BYTES as u64 + 1);
    assert_eq!(decode(&fs::read(a).unwrap()).unwrap(), (1, sample(3)));
}
