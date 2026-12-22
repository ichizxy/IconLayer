use super::*;
use crate::snapshot::Source;
use std::{fs, path::Path};

// Populate the real v2 file without 8192 fsyncs. Each synthetic lifecycle
// differs in creation time, and reuses the same valid lossless image.
pub(crate) fn fill_fixture(root: &Path, item: &Bound, count: usize) -> AppResult<()> {
    if !crate::session::isolated() || !root.starts_with(crate::fixture::target()?) {
        return Err("仅用于隔离样本".into());
    }
    let mut store = Store::open(root.to_owned())?;
    let rows = std::slice::from_ref(item);
    let mut next = store.prepare(0, rows, None, sample(0xff132456))?;
    let (key, art) = next.next.first_key_value().unwrap();
    let (mut key, art) = (key.clone(), art.clone());
    let index = key.identity.len() - 8;
    for n in 1..count {
        key.identity[index..].copy_from_slice(&(n as u64).to_le_bytes());
        next.next.insert(key.clone(), art.clone());
    }
    assert_eq!(next.next.len(), count);
    store.apply(0, rows, next, None)?;
    Ok(())
}

#[test]
fn cleanup_keeps_ambiguous_aliases_defaults_hidden_files_and_both_bin_states() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("sync-icon-clean")?;
    let dir = root.join("desktop");
    let public = root.join("public");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&public).unwrap();
    let source = Source::isolated(&dir, &public, vec![])?;
    let [a, b, c, d] = ["A", "B", "C", "D"].map(|name| dir.join(name));
    let first = create(&a)?;
    fs::hard_link(&a, &b).unwrap();
    let bin = Bound::item("::{645FF040-5081-101B-9F08-00AA002F954E}".into(), None);
    let removed = dir.join("removed");
    let mut store = Store::open(root.clone())?;
    let original = [
        first,
        source.root.child(&b)?,
        create(&public.join("unlisted"))?,
        bin.clone(),
        create(&removed)?,
    ];
    for (id, full) in [
        (0, None),
        (2, None),
        (3, Some(false)),
        (3, Some(true)),
        (4, None),
    ] {
        store.commit(id, &original, full, sample(0xff345678))?;
    }
    fs::rename(&a, &c).unwrap();
    fs::rename(&b, &d).unwrap();
    fs::rename(&removed, root.join("away")).unwrap();
    let current = [source.root.child(&c)?, source.root.child(&d)?, bin.clone()];
    store.bind(&current);
    assert!(store.artwork(0, &current[0], None).is_none());
    let plan = store.unbound(&current).unwrap().review(&source).unwrap();
    assert_eq!(plan.count(), 1);
    let next = store.prepare(0, &current, None, Change::Clean)?;
    store.apply(0, &current, next, Some(plan.confirm(&source)?))?;
    let mut store = Store::open(root)?;
    assert_eq!(store.entries.len(), 5);
    for full in [false, true] {
        assert!(store.artwork(2, &bin, Some(full)).is_some());
    }
    fs::rename(&d, &b).unwrap();
    let known = [
        source.root.child(&c)?,
        source.root.child(&b)?,
        original[2].clone(),
    ];
    store.bind(&known);
    assert!(store.artwork(0, &known[0], None).is_some());
    assert!(store.artwork(1, &known[1], None).is_none());
    assert!(store.artwork(2, &known[2], None).is_some());
    assert!(store.unbound(&known).is_none());
    Ok(())
}

// Force the collision seen when a directory timestamp has not advanced.
// The old stamp-only publish check must fail this test even on a slow host.
fn unchanged_directory_stamp(dir: &Path, change: impl FnOnce()) {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};

    let before = crate::snapshot::stamp(dir.as_os_str()).unwrap();
    let modified = dir.metadata().unwrap().modified().unwrap();
    change();
    fs::File::options()
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(dir)
        .and_then(|file| file.set_modified(modified))
        .unwrap();
    assert_eq!(crate::snapshot::stamp(dir.as_os_str()), Some(before));
}

#[test]
fn cleanup_rechecks_sources_and_store_before_one_atomic_write() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("sync-icon-stale")?;
    let dir = root.join("desktop");
    let public = root.join("public");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&public).unwrap();
    let source = Source::isolated(&dir, &public, vec![])?;
    let away = root.join("away");
    let original = dir.join("old");
    fill_fixture(&root, &create(&original)?, 1)?;
    let current = [create(&dir.join("active"))?];
    let mut store = Store::open(root.clone())?;
    let saved = root.join("IconLayer/icons.bin");
    let bytes = fs::read(&saved).unwrap();
    let review = |s: &Store| s.unbound(&current).unwrap().review(&source);
    assert!(
        review(&store).is_none(),
        "incomplete display cannot prove absence"
    );
    fs::rename(&original, &away).unwrap();
    let stale = Bound::item(original.clone().into_os_string(), None);
    assert!(store.unbound(&[stale]).is_none());
    let mut incomplete = source.clone();
    incomplete.check_redirect(true, None)?;
    incomplete.read();
    incomplete.check_redirect(true, Some(&public))?;
    assert!(
        store
            .unbound(&current)
            .unwrap()
            .review(&incomplete)
            .is_none()
    );
    let plan = review(&store).unwrap();
    source.check_redirect(true, None)?;
    assert!(review(&store).is_none());
    assert!(plan.confirm(&source).is_err());
    source.check_redirect(true, Some(&public))?;
    let plan = review(&store).unwrap();
    fs::rename(&away, &original).unwrap();
    assert!(plan.confirm(&source).is_err(), "returned during modal");
    fs::rename(&original, &away).unwrap();
    let submit = |s: &mut Store, proof| {
        let pending = s.prepare(0, &current, None, sample(0xff123456))?;
        s.apply(0, &current, pending, Some(proof))
    };
    let verified = review(&store).unwrap().confirm(&source)?;
    unchanged_directory_stamp(&dir, || fs::rename(&away, &original).unwrap());
    assert!(
        submit(&mut store, verified).is_err(),
        "returned before publish"
    );
    assert_eq!(fs::read(&saved).unwrap(), bytes);
    assert_eq!(fs::read_dir(saved.parent().unwrap()).unwrap().count(), 1);
    assert_eq!(store.entries.len(), 1);
    assert!(store.artwork(0, &current[0], None).is_none());
    fs::rename(&original, &away).unwrap();
    let lock = root.join("IconLayer/icons.lock");
    fs::write(&lock, b"busy").unwrap();
    let verified = review(&store).unwrap().confirm(&source)?;
    assert!(submit(&mut store, verified).is_err());
    assert_eq!(fs::read(&lock).unwrap(), b"busy");
    fs::remove_file(&lock).unwrap();
    assert_eq!(fs::read(&saved).unwrap(), bytes);
    assert_eq!(store.entries.len(), 1);
    assert!(store.artwork(0, &current[0], None).is_none());
    let verified = review(&store).unwrap().confirm(&source)?;
    let mut other = Store::open(root.clone())?;
    other.commit(0, &current, None, sample(0xff987654))?;
    let updated = fs::read(&saved).unwrap();
    assert!(submit(&mut store, verified).is_err());
    assert_eq!(fs::read(&saved).unwrap(), updated);
    assert_eq!(store.entries.len(), 1);
    assert_eq!(Store::open(root)?.entries.len(), 2);
    Ok(())
}

#[test]
fn cleanup_rechecks_hidden_public_aliases_even_when_the_stamp_matches() -> AppResult<()> {
    use windows::{
        Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE, SetFileAttributesW,
        },
        core::HSTRING,
    };

    crate::session::isolate();
    let root = crate::fixture::fresh_dir("sync-icon-alias")?;
    let dir = root.join("desktop");
    let public = root.join("public");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&public).unwrap();
    let source = Source::isolated(&dir, &public, vec![])?;
    let current = [create(&dir.join("active"))?];
    let original = public.join("original");
    let item = create(&original)?;
    fill_fixture(&root, &item, 1)?;
    let mut store = Store::open(root.clone())?;
    assert!(
        store
            .unbound(&[item.with_attributes(FILE_ATTRIBUTE_OFFLINE)])
            .is_none()
    );
    let away = root.join("away");
    fs::rename(&original, &away).unwrap();
    let plan = store.unbound(&current).unwrap().review(&source).unwrap();
    let pending = store.prepare(0, &current, None, Change::Clean)?;
    let verified = plan.confirm(&source)?;
    let alias = public.join("different name");
    unchanged_directory_stamp(&public, || {
        fs::hard_link(&away, &alias).unwrap();
        unsafe {
            SetFileAttributesW(&HSTRING::from(alias.as_os_str()), FILE_ATTRIBUTE_HIDDEN).unwrap();
        }
    });
    assert!(store.apply(0, &current, pending, Some(verified)).is_err());
    assert!(store.unbound(&current).unwrap().review(&source).is_none());
    let mut reopened = Store::open(root)?;
    let returned = Bound::directory(&public)?.child(&alias)?;
    reopened.bind(std::slice::from_ref(&returned));
    assert!(reopened.artwork(0, &returned, None).is_some());
    Ok(())
}

fn sample(color: u32) -> Change {
    Change::Replace(Image {
        w: SIDE,
        h: SIDE,
        data: vec![color; (SIDE * SIDE) as usize],
    })
}

fn create(path: &Path) -> AppResult<Bound> {
    fs::write(path, b"isolated desktop sample").map_err(|e| e.to_string())?;
    Bound::directory(path.parent().unwrap())?
        .child(path)
        .map_err(Into::into)
}

#[test]
fn object_identity_not_path_or_timestamp_owns_the_crop() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("icon-identity")?;
    let data = root.join("IconLayer/icons.bin");
    let old = root.join("before.lnk");
    let new = root.join("after.lnk");
    let original = create(&old)?;
    let mut store = Store::open(root.clone())?;
    assert!(!data.exists());
    store.commit(0, &[original], None, sample(0x80402010))?;
    fs::rename(&old, &new).map_err(|e| e.to_string())?;
    let changed = create(&new)?;
    let replacement = create(&old)?;
    let sources = [replacement, changed];
    let mut store = Store::open(root.clone())?;
    store.bind(&sources);
    assert!(store.artwork(0, &sources[0], None).is_none());
    let art = store.artwork(1, &sources[1], None).unwrap();
    for px in [32, 48, 72, 96, 144, SIDE] {
        assert_eq!(art.scaled(px)?.data, vec![0x80402010; (px * px) as usize]);
    }
    store.commit(1, &sources, None, Change::Restore)?;
    assert!(Store::open(root)?.entries.is_empty());
    Ok(())
}

#[test]
fn folder_alias_and_namespace_images_do_not_leak() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("icon-keys")?;
    let dir = Bound::directory(&root)?;
    let first = root.join("one.txt");
    let second = root.join("two.txt");
    let item = create(&first)?;
    fs::hard_link(&first, &second).map_err(|e| e.to_string())?;
    let folder = root.join("folder");
    fs::create_dir(&folder).map_err(|e| e.to_string())?;
    let sources = [
        item,
        dir.child(&second)?,
        dir.child(&folder)?,
        Bound::item("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into(), None),
        Bound::item("::{645FF040-5081-101B-9F08-00AA002F954E}".into(), None),
    ];
    let mut store = Store::open(root.clone())?;
    for (id, item) in sources.iter().enumerate().take(4) {
        assert!(store.artwork(id, item, None).is_none());
        store.commit(id, &sources, None, sample(0xff000000 | id as u32))?;
    }
    assert!(store.commit(4, &sources, None, sample(0xff665533)).is_err());
    store.commit(4, &sources, Some(false), sample(0xffaa0000))?;
    assert!(store.artwork(4, &sources[4], Some(true)).is_none());
    store.commit(4, &sources, Some(true), sample(0xff0000bb))?;
    let mut store = Store::open(root)?;
    store.bind(&sources);
    for (id, item) in sources.iter().enumerate().take(4) {
        let art = store.artwork(id, item, None).unwrap();
        assert_eq!(art.scaled(SIDE)?.data[0], 0xff000000 | id as u32);
    }
    assert!(store.artwork(4, &sources[4], None).is_none());
    store.commit(4, &sources, Some(true), Change::Restore)?;
    assert!(store.artwork(4, &sources[4], Some(true)).is_none());
    assert_eq!(
        store
            .artwork(4, &sources[4], Some(false))
            .unwrap()
            .scaled(SIDE)?
            .data[0],
        0xffaa0000
    );
    Ok(())
}

#[test]
fn stale_window_replaced_file_and_corrupt_collection_keep_previous_bytes() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("icon-conflict")?;
    let path = root.join("sample.txt");
    let sources = [create(&path)?];
    let mut first = Store::open(root.clone())?;
    let mut other = Store::open(root.clone())?;
    let data = root.join("IconLayer/icons.bin");
    first.commit(0, &sources, None, sample(0xff800012))?;
    let original = fs::read(&data).unwrap();
    assert!(other.commit(0, &sources, None, sample(0xff010203)).is_err());
    fs::rename(&path, root.join("moved")).unwrap();
    create(&path)?;
    assert!(first.commit(0, &sources, None, Change::Restore).is_err());
    assert_eq!(original, fs::read(&data).unwrap());
    assert_eq!(fs::read_dir(data.parent().unwrap()).unwrap().count(), 1);
    fs::write(&data, &original[1..]).unwrap();
    assert!(Store::open(root).is_err());
    assert_eq!(fs::read(data).unwrap(), &original[1..]);
    Ok(())
}

#[test]
fn hard_link_default_sibling_survives_move_rename_reedit_and_restore() -> AppResult<()> {
    crate::check::menus::private(|| {
        use crate::shell::Images;
        let root = crate::fixture::fresh_dir("icon-links")?;
        println!("hard links: {}", crate::fixture::evidence(&root));
        let dir = root.join("desktop");
        fs::create_dir(&dir).unwrap();
        let (a, b, c) = (dir.join("A.txt"), dir.join("B.txt"), dir.join("C.txt"));
        let away = root.join("away.txt");
        let unrelated = create(&dir.join("not-an-alias.txt"))?;
        let parent = Bound::directory(&dir)?;
        create(&a)?;
        fs::hard_link(&a, &b).unwrap();
        let sources = vec![parent.child(&a)?, parent.child(&b)?, unrelated];
        let mut images = Images::stock()?;
        images.replace(sources, &[None; 3]);
        images.use_custom_icons(Ok(root.clone()));
        let saved = root.join("IconLayer/icons.bin");
        let verify = |items: &[Bound], expected: &[Option<u32>]| -> AppResult<()> {
            let mut reopened = Store::open(root.clone())?;
            reopened.bind(items);
            for (row, item) in items.iter().enumerate() {
                let actual = reopened
                    .artwork(row, item, None)
                    .map(|a| a.scaled(SIDE).unwrap().data[0]);
                assert_eq!(actual, expected[row]);
            }
            Ok(())
        };
        const FIRST: u32 = 0xff2255aa;
        const NEXT: u32 = 0xffaa6600;
        images.edit_icon(0, None, sample(FIRST))?;
        let version = crate::snapshot::stamp(saved.as_os_str()).unwrap();
        let store = Store::open(root.clone())?;
        assert_eq!(
            store.entries.len(),
            2,
            "only A and B belong in the collection"
        );
        assert_eq!(store.entries.values().filter(|v| v.is_some()).count(), 1);
        images.settle_fixture(0, 72)?;
        images.settle_fixture(1, 72)?;
        let default = images.peek(1, 72).data.clone();
        assert_eq!(images.peek(0, 72).data[0], FIRST);

        fs::rename(&a, &away).unwrap();
        let remaining = [parent.child(&b)?];
        images.replace(remaining.to_vec(), &[Some(1)]);
        images.settle_fixture(0, 72)?;
        assert_eq!(images.peek(0, 72).data, default);
        assert!(images.preview_icon(0)?.1.is_none());
        verify(&remaining, &[None])?;

        fs::rename(&away, &c).unwrap();
        let rows = [parent.child(&b)?, parent.child(&c)?];
        images.replace(rows.to_vec(), &[Some(0), None]);
        verify(&rows, &[None, Some(FIRST)])?;
        for row in 0..2 {
            images.settle_fixture(row, 72)?;
            images.settle_fixture(row, 96)?;
        }
        assert_eq!(images.peek(0, 72).data, default);
        assert_eq!(images.peek(1, 96).data[0], FIRST);
        assert_eq!(
            crate::snapshot::stamp(saved.as_os_str()),
            Some(version),
            "no refresh write"
        );

        images.edit_icon(1, None, sample(NEXT))?;
        verify(&rows, &[None, Some(NEXT)])?;
        for px in [72, 96] {
            for row in 0..2 {
                assert!(
                    images.kind(row, px).is_none(),
                    "invalidate all affected sizes"
                );
                images.settle_fixture(row, px)?;
            }
            assert_eq!(images.peek(0, px).data, default);
            assert_eq!(images.peek(1, px).data[0], NEXT);
        }
        images.edit_icon(1, None, Change::Restore)?;
        verify(&rows, &[None, None])?;
        assert!(Store::open(root)?.entries.is_empty());
        println!(
            "A customized, B native; A moved away, returned as C, re-edited and restored. Reload and 72/96px cache verified."
        );
        Ok(())
    })
}

#[test]
fn renamed_hard_link_is_unique_only_after_matching_known_defaults() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("icon-alias-rename")?;
    let dir = Bound::directory(&root)?;
    let [a, b, c, d] = ["A", "B", "C", "D"].map(|name| root.join(name));
    create(&a)?;
    fs::hard_link(&a, &b).unwrap();
    let original = [dir.child(&a)?, dir.child(&b)?];
    let mut store = Store::open(root.clone())?;
    store.commit(0, &original, None, sample(0xff2266aa))?;
    fs::rename(&a, &c).unwrap();
    let renamed = [dir.child(&b)?, dir.child(&c)?];
    let mut fresh = Store::open(root.clone())?;
    for current in [&mut fresh, &mut store] {
        current.bind(&renamed);
        assert!(current.artwork(0, &renamed[0], None).is_none());
        assert!(current.artwork(1, &renamed[1], None).is_some());
    }
    fs::rename(&b, &d).unwrap();
    let ambiguous = [dir.child(&c)?, dir.child(&d)?];
    let mut fresh = Store::open(root.clone())?;
    fresh.bind(&ambiguous);
    assert!(fresh.artwork(0, &ambiguous[0], None).is_none());
    assert!(fresh.artwork(1, &ambiguous[1], None).is_none());
    fresh.commit(0, &ambiguous, None, sample(0xff441100))?;
    let mut fresh = Store::open(root)?;
    fresh.bind(&ambiguous);
    assert_eq!(
        fresh
            .artwork(0, &ambiguous[0], None)
            .unwrap()
            .scaled(SIDE)?
            .data[0],
        0xff441100
    );
    assert!(fresh.artwork(1, &ambiguous[1], None).is_none());
    Ok(())
}
