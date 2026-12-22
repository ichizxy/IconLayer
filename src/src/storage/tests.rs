use super::*;
use crate::{fixture, icon, settings, shelf};
use desktop_settings::{Preferences, codec};

#[test]
fn package_storage_does_not_depend_on_the_working_directory() -> AppResult<()> {
    let package = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    if cfg!(feature = "portable") {
        assert_eq!(fixture::local_data()?, package);
        assert_eq!(Slot::Settings.directory(&package)?, package.join("config"));
        assert_eq!(Slot::Shelf.directory(&package)?, package.join("data"));
        assert_eq!(Slot::Icons.directory(&package)?, package.join("data"));
    } else {
        assert_eq!(
            Slot::Settings.directory(&package)?,
            package.join("IconLayer")
        );
    }
    let isolated = package.join("isolated");
    for slot in [Slot::Settings, Slot::Shelf, Slot::Icons] {
        assert_eq!(slot.directory(&isolated)?, isolated.join("IconLayer"));
    }
    Ok(())
}

#[test]
fn only_the_same_record_is_busy_during_the_final_reread() -> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("record-writers")?;
    let dir = root.join("IconLayer");
    let settings = settings::Session::fixture(root.clone());
    let mut shelf = shelf::Store::isolated(&root)?;
    let icons = icon::Store::open(root.clone())?;
    assert!(!dir.exists());

    let original = Preferences::default();
    settings.commit(original.clone())?;
    let next = Preferences {
        checkboxes: !original.checkboxes,
        ..original.clone()
    };
    let competing = Preferences {
        badges: !original.badges,
        ..original.clone()
    };
    let source = root.join("source");
    fs::write(&source, b"one fixture").unwrap();
    let item = Bound::directory(&root)?.child(&source)?;
    let record = FixedFile {
        slot: Slot::Settings,
        limit: codec::LIMIT,
        io: "io",
        invalid: codec::INVALID,
        conflict: "conflict",
    };

    // Enter the second writer after reading the same base but before
    // replacing it, without sleeps or depending on the OS thread schedule.
    record.replace(
        &root,
        codec::encode(&next)?.as_bytes(),
        Some(&original),
        |bytes| {
            let observed = codec::decode(std::str::from_utf8(bytes).unwrap())?;
            assert!(settings.commit(competing.clone()).is_err());
            assert_eq!(settings.current(), original);
            shelf.save(&shelf::Workspace::default())?;
            icon::fill_fixture(&root, &item, 1)?;
            Ok(observed)
        },
    )?;
    assert!(settings.commit(competing).is_err());
    assert_eq!(settings.current(), original);
    assert_eq!(settings::Session::fixture(root.clone()).current(), next);
    assert_eq!(shelf::Store::isolated(&root)?.record(), shelf.record());
    assert!(icons.artwork(0, &item, None).is_none());
    let mut reopened = icon::Store::open(root)?;
    reopened.bind(std::slice::from_ref(&item));
    assert!(reopened.artwork(0, &item, None).is_some());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
    Ok(())
}
