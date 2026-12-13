use super::*;
use std::{fs, path::Path};

fn sample(color: u32) -> Change {
    Change::Replace(Image {
        w: SIDE,
        h: SIDE,
        data: vec![color; (SIDE * SIDE) as usize],
    })
}

fn create(path: &Path) -> AppResult<Bound> {
    fs::write(path, b"isolated desktop sample").map_err(|e| e.to_string())?;
    Bound::directory(path.parent().unwrap())?.child(path)
}

#[test]
fn object_identity_not_path_or_timestamp_owns_the_crop() -> AppResult<()> {
    crate::check::isolate();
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
    crate::check::isolate();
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
    crate::check::isolate();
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
    crate::check::isolate();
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
