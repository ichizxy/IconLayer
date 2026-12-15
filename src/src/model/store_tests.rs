use super::*;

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
fn sample(col: i32) -> LayoutRecord {
    let object = ObjectKey {
        identity: vec![1, 2, 3],
        leaf: vec![0xff, 0xdc],
    };
    LayoutRecord {
        view: View::default(),
        rows: vec![(
            object.clone(),
            Home {
                screen: "副屏 B".into(),
                work: Rect {
                    left: -1000,
                    right: 0,
                    top: -200,
                    bottom: 600,
                },
                physical: 144,
                measured: 144,
                col,
                row: 1,
                dx: 0,
                dy: 0,
            },
        )],
        focus: Some(object),
    }
}
#[test]
fn writer_exclusion_atomic_rollover_and_corrupt_slot_recovery() {
    let dir = workspace();
    let (mut s, first) = LayoutStore::open(&dir).unwrap();
    assert!(first.is_none() && s.generation() == 0);
    assert!(LayoutStore::open(&dir).is_err());
    let mut state = sample(1);
    state.view = View {
        visible: false,
        grid: false,
        auto: false,
        size: IconSize::Small,
        sort: Some(Sort::Modified),
    };
    state.rows[0].1.measured = 96;
    state.rows[0].1.dx = -34;
    state.rows[0].1.dy = 12;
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
    let mut interrupted = encode(&sample(4), 2, VERSION).unwrap();
    interrupted.truncate(interrupted.len() / 2);
    fs::write(dir.join(".pending-interrupted"), &interrupted).unwrap();
    drop(s);
    let (mut s, recovered) = LayoutStore::open(&dir).unwrap();
    assert_eq!(recovered, Some(sample(3)));
    let foreign = dir.join(SLOTS[1]);
    fs::write(&foreign, b"concurrent replacement").unwrap();
    assert!(s.save(&sample(4)).is_err());
    assert_eq!(s.generation(), 1);
    assert_eq!(fs::read(foreign).unwrap(), b"concurrent replacement");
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
    let legacy = encode(&sample(4), 1, 1).unwrap();
    fs::write(dir.join(SLOTS[0]), &legacy).unwrap();
    let (mut s, old) = LayoutStore::open(&dir).unwrap();
    assert_eq!(old, Some(sample(4)));
    s.save(old.as_ref().unwrap()).unwrap();
    assert_eq!(s.generation(), 2);
    assert_eq!(fs::read(dir.join(SLOTS[0])).unwrap(), legacy);
    assert_eq!(fs::read(dir.join(SLOTS[1])).unwrap()[4], VERSION);
    drop(s);
    let future = b"ILYT\x03unknown future format";
    fs::write(dir.join(SLOTS[1]), future).unwrap();
    fs::write(dir.join(SLOTS[0]), b"invalid old").unwrap();
    assert!(LayoutStore::open(&dir).is_err());
    assert_eq!(fs::read(dir.join(SLOTS[1])).unwrap(), future);
    assert_eq!(fs::read(dir.join(SLOTS[0])).unwrap(), b"invalid old");
}

#[test]
fn invalid_dimensions_duplicate_keys_and_every_truncation_are_rejected() {
    let mut bad = sample(0);
    bad.rows[0].1.measured = 0;
    assert!(decode(&encode(&bad, 3, VERSION).unwrap()).is_err());
    bad.rows.push(bad.rows[0].clone());
    assert!(encode(&bad, 1, VERSION).is_err());
    let bytes = encode(&sample(0), 3, VERSION).unwrap();
    for end in 0..bytes.len() {
        assert!(decode(&bytes[..end]).is_err());
    }
}

#[test]
fn oversized_garbage_is_quarantined_without_hiding_a_valid_neighbor() {
    let dir = workspace();
    let a = dir.join(SLOTS[0]);
    let b = dir.join(SLOTS[1]);
    let good = encode(&sample(3), 1, VERSION).unwrap();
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
    fs::write(&a, encode(&sample(3), 1, VERSION).unwrap()).unwrap();
    fs::write(&b, encode(&sample(2), 2, VERSION).unwrap()).unwrap();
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
    assert!(LayoutStore::open(&dir).is_err());
    assert_eq!(fs::metadata(&b).unwrap().len(), MAX_BYTES as u64 + 1);
    assert_eq!(decode(&fs::read(a).unwrap()).unwrap(), (1, sample(3)));
}
