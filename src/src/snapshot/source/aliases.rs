//! Simulate two directory APIs returning the same older record. Only
//! their observation time is controlled; identity, bytes and visibility
//! are from actual files in a fresh root. No live Shell access.
use super::*;

const DISPLAY: Visibility = Visibility {
    hidden: false,
    protected: false,
    extensions: false,
};

#[test]
fn shell_recheck_allows_a_root_move_and_rejects_the_replacement_even_with_the_same_child()
-> AppResult<()> {
    crate::session::isolate();
    let dir = fixture::fresh_dir("sync")?;
    let primary = dir.join("primary");
    let public = dir.join("public");
    let moved = dir.join("moved");
    fs::create_dir(&primary).unwrap();
    fs::create_dir(&public).unwrap();
    let child = primary.join("same.txt");
    fs::write(&child, b"same").unwrap();
    let mut source = Source::isolated(&primary, &public, vec![])?;
    let row = source.read().pop().unwrap();
    let previous = HashMap::from([(row.item.source.clone(), row.version.unwrap())]);
    {
        let check = source.shell_recheck(Some(&previous));
        let matched = check(child.as_os_str());
        assert!(matched.is_none() || matched == row.version);
        fs::rename(&primary, &moved).unwrap();
        assert!(check(child.as_os_str()).is_none());
        fs::create_dir(&primary).unwrap();
        fs::rename(moved.join("same.txt"), &child).unwrap();
        assert_eq!(stamp(child.as_os_str()), row.version);
        assert!(check(child.as_os_str()).is_none());
        assert!(source.root.validate().is_err());
    }
    assert!(source.reconcile(&previous).is_empty());
    assert!(source.incomplete());
    Ok(())
}

#[test]
fn shell_rechecks_only_known_single_files_and_drops_stale_labels() -> AppResult<()> {
    crate::session::isolate();
    let dir = fixture::fresh_dir("sync")?;
    let a = dir.join("primary");
    let b = dir.join("public");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let path = a.join("one.txt");
    let other = b.join("one.txt");
    let folder = b.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(&path, b"first").unwrap();
    fs::write(&other, b"second").unwrap();
    let mut source = Source::isolated(&a, &b, vec![])?;
    let before: HashMap<_, _> = source
        .read()
        .into_iter()
        .map(|row| (row.item.source, row.version.unwrap()))
        .collect();
    let version = before[path.as_os_str()];
    assert!(source.shell_recheck(None)(path.as_os_str()).is_none());
    let supported = inventory::ShellRoot::capture(&source.root).is_some()
        && inventory::single_unchanged(
            &source.root.lock_directory()?,
            &HSTRING::from("one.txt"),
            &version,
        );
    {
        let check = source.shell_recheck(Some(&before));
        assert_eq!(check(path.as_os_str()), supported.then_some(version));
        assert!(check(folder.as_os_str()).is_none());
        fs::write(&other, b"changed").unwrap();
        assert!(check(other.as_os_str()).is_none());
        fs::hard_link(&path, dir.join("outside.txt")).unwrap();
        assert!(check(path.as_os_str()).is_none());
    }
    let hint = Entry {
        item: Item {
            source: path.clone().into(),
            name: "friendly".into(),
        },
        parsing: "special".into(),
        version: Some(version),
    };
    let hints = HashMap::from([(hint.item.source.clone(), hint)]);
    let scan = || enumerate(&source.root, DISPLAY, &hints, Some(&before));
    assert_eq!(scan()?[0].item.name, "friendly");
    fs::rename(&path, dir.join("previous.txt")).unwrap();
    fs::write(&path, b"first").unwrap();
    let row = scan()?.pop().unwrap();
    assert_eq!(row.item.name, "one.txt");
    assert_eq!(row.parsing, path);
    assert_eq!(row.version, stamp(path.as_os_str()));
    assert!(!row.version.unwrap().same_file(&version));
    source.check_redirect(false, Some(&b))?;
    assert!(source.shell_recheck(Some(&before))(path.as_os_str()).is_none());
    Ok(())
}

#[test]
fn automatic_comparison_checks_late_aliases_and_does_not_follow_redirection() -> AppResult<()> {
    crate::session::isolate();
    let dir = fixture::fresh_dir("sync")?;
    let primary = dir.join("primary");
    let public = dir.join("public");
    fs::create_dir(&primary).unwrap();
    fs::create_dir(&public).unwrap();
    let name = primary.join("one.txt");
    let alias = dir.join("outside.txt");
    fs::write(&name, b"first").unwrap();
    let mut source = Source::isolated(&primary, &public, vec![])?;
    let before = source.read();
    assert_eq!(before.len(), 1);
    if inventory::read(&source.root).is_some() {
        assert!(source.unchanged(&before, true));
    }
    fs::hard_link(&name, &alias).unwrap();
    fs::write(&alias, b"through alias").unwrap();
    assert!(!source.unchanged(&before, false));
    let after = source.read();
    assert_ne!(after[0].version, before[0].version);
    fs::write(public.join("new.txt"), b"new").unwrap();
    assert!(!source.unchanged(&after, true));
    let both = source.read();
    source.check_redirect(false, Some(&public))?;
    assert!(!source.unchanged(&both, true));
    Ok(())
}

#[test]
fn stale_directory_pair_must_not_mask_a_write_through_another_name() -> AppResult<()> {
    let dir = fixture::fresh_dir("sync")?;
    let _lease = Bound::directory(&dir)?.lock_directory()?;
    let root = dir.join("primary");
    fs::create_dir(&root).unwrap();
    let origin = Bound::directory(&root)?;
    let lease = origin.lock_directory()?;
    let mut failures = 0;
    for late in [false, true] {
        let a = root.join(format!("A-{late}.txt"));
        let b = dir.join(format!("B-{late}.txt"));
        fs::write(&a, b"red").unwrap();
        if !late {
            fs::hard_link(&a, &b).unwrap();
        }
        let path = a.as_os_str();
        let before = stamp(path).ok_or("fixture stamp")?;
        let old = Bound::item(path.into(), Some(before));
        let batch = inventory::read(&origin).ok_or("fixture requires file ID directory info")?;
        let record = batch.get(a.file_name().unwrap()).copied();
        assert_eq!(record, Some(before));
        if late {
            fs::hard_link(&a, &b).unwrap();
        }
        fs::write(&b, b"blue").unwrap();
        let after = stamp(b.as_os_str()).ok_or("external stamp")?;
        assert!(before.same_file(&after) && before.size == 3 && after.size == 4);
        let hint = Entry {
            item: Item {
                name: "friendly".into(),
                source: path.into(),
            },
            parsing: "new-parsing".into(),
            version: Some(after),
        };
        let lookup = |attrs, previous, inventory, hint| {
            resolve(
                &lease,
                path.into(),
                attrs,
                DISPLAY,
                previous,
                inventory,
                hint,
            )
        };
        let no_hint = lookup(before.attributes, Some(before), record, None).unwrap();
        let hinted = lookup(before.attributes, Some(before), record, Some(&hint)).unwrap();
        let fresh = no_hint.version == Some(after) && hinted.version == Some(after);
        let label = hinted.item.name == "friendly" && hinted.parsing == hint.parsing;
        assert!(old.validate().is_err());
        assert_eq!(fs::read(&a).unwrap(), b"blue");

        let set = |attr| unsafe {
            SetFileAttributesW(
                &HSTRING::from(b.as_os_str()),
                FILE_FLAGS_AND_ATTRIBUTES(attr),
            )
            .unwrap();
        };
        set(after.attributes | FILE_ATTRIBUTE_HIDDEN.0);
        let hidden = stamp(b.as_os_str()).unwrap();
        assert!(!DISPLAY.visible(hidden.attributes));
        let hide = lookup(after.attributes, Some(after), Some(after), None).is_none();
        set(after.attributes);
        let show = lookup(hidden.attributes, None, Some(hidden), None).is_some();

        fs::rename(&a, dir.join(format!("parked-{late}"))).unwrap();
        let missing = lookup(after.attributes, Some(after), Some(after), Some(&hint));
        let unavailable = missing.and_then(|r| r.version).is_none();
        fs::write(&a, b"blue").unwrap();
        let replacement = lookup(after.attributes, Some(after), Some(after), Some(&hint)).unwrap();
        let actual = stamp(path).unwrap();
        let replaced = !actual.same_file(&after)
            && replacement.version == Some(actual)
            && replacement.parsing == path
            && replacement.item.name != "friendly";
        assert!(Bound::item(path.into(), Some(after)).validate().is_err());
        let pass = fresh && label && hide && show && unavailable && replaced;
        let status = if pass { "pass" } else { "fail" };
        let evidence = fixture::evidence(&dir);
        println!(
            r#"{{"sync":"stale-directory-pair","link_created_after_scan":{late},"expected":{{"bytes":4,"hint":true,"hide":true,"show":true,"absent_unbound":true,"replacement_fresh":true}},"actual":{{"bytes":{},"hinted_bytes":{},"hint":{label},"hide":{hide},"show":{show},"absent_unbound":{unavailable},"replacement_fresh":{replaced}}},"status":"{status}","evidence":"{evidence}"}}"#,
            no_hint.version.unwrap().size,
            hinted.version.unwrap().size,
        );
        failures += usize::from(!pass);
    }
    assert_eq!(
        failures, 0,
        "stale directory data overrode file identity or visibility"
    );
    Ok(())
}

#[test]
fn rescan_leaves_parent_and_child_names_reusable() -> AppResult<()> {
    use std::os::windows::fs::OpenOptionsExt;
    crate::session::isolate();
    let dir = fixture::fresh_dir("sync")?;
    let _lease = Bound::directory(&dir)?.lock_directory()?;
    let primary = dir.join("primary");
    let public = dir.join("public");
    fs::create_dir(&primary).unwrap();
    fs::create_dir(&public).unwrap();
    let a = primary.join("A.txt");
    let next = dir.join("new.txt");
    fs::write(&a, b"blue").unwrap();
    fs::write(&next, b"new").unwrap();

    let mut source = Source::isolated(&primary, &public, vec![])?;
    let before = source.read().pop().unwrap();
    let previous = HashMap::from([(before.item.source, before.version.unwrap())]);
    let row = source.reconcile(&previous).pop().unwrap();
    let old = source.bind(&row.item, row.version);
    old.validate()?;
    drop(
        fs::File::options()
            .write(true)
            .share_mode(0)
            .open(&a)
            .unwrap(),
    );
    fs::write(&a, b"orange").unwrap();
    assert_eq!(fs::read(&a).unwrap(), b"orange");
    fs::rename(&next, &a).unwrap();
    assert_eq!(fs::read(&a).unwrap(), b"new");
    assert!(!old.valid());
    fs::remove_file(&a).unwrap();
    fs::File::create_new(&a).unwrap();
    // Even a zero-access, fully shared child handle can prevent moving
    // the parent on Windows. Keep the source and bindings alive here.
    let moved = dir.join("moved");
    fs::rename(&primary, &moved).unwrap();
    assert!(moved.join("A.txt").is_file() && !primary.exists());
    assert!(!old.valid() && !source.root.valid());
    let evidence = fixture::evidence(&dir);
    println!(
        r#"{{"sync":"rescan-no-retained-handle","status":"pass","expected":"exclusive open, rewrite, replacement, reuse, parent rename","actual":"all succeeded; old binding invalid","evidence":"{evidence}"}}"#
    );
    Ok(())
}
