use super::*;
use desktop_organizer::{
    application::ports::FileCatalog, infrastructure::watch::CatalogFeed,
    platform::windows::catalog::WindowsCatalog,
};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{System::Com::*, UI::Shell::*},
    core::{Interface, PCWSTR},
};
struct Apartment;
impl Apartment {
    fn new() -> Self {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        }
        Self
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn link(f: &Fixture, name: &str, target: &str) -> PathBuf {
    let path = f.desktop.join(name);
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        if target.starts_with("::{") {
            let mut pidl = std::ptr::null_mut();
            SHParseDisplayName(PCWSTR(wide(target).as_ptr()), None, &mut pidl, 0, None).unwrap();
            let set = link.SetIDList(pidl);
            CoTaskMemFree(Some(pidl.cast()));
            set.unwrap();
        } else {
            link.SetPath(PCWSTR(wide(target).as_ptr())).unwrap();
        }
        let file: IPersistFile = link.cast().unwrap();
        file.Save(PCWSTR(wide(&path.to_string_lossy()).as_ptr()), true)
            .unwrap();
    }
    path
}
fn status(scan: &DirectorySnapshot, path: &Path) -> Option<ShortcutStatus> {
    scan.items
        .iter()
        .find(|i| i.target.file_path() == Some(path))
        .unwrap()
        .metadata
        .shortcut
        .clone()
}
#[test]
fn native_reader_preserves_link_bytes_and_distinguishes_missing_corrupt_virtual_url_and_environment()
 {
    let _com = Apartment::new();
    let f = Fixture::new();
    let target = f.outside.join("实际文件.txt");
    fs::write(&target, b"target content").unwrap();
    let a = link(&f, "available.lnk", &target.to_string_lossy());
    let b = link(
        &f,
        "missing.lnk",
        &f.outside.join("missing.txt").to_string_lossy(),
    );
    let folder = link(&f, "folder.lnk", &f.outside.to_string_lossy());
    let env = link(&f, "environment.lnk", "%ComSpec%");
    let virtual_item = link(
        &f,
        "computer.lnk",
        "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
    );
    let corrupt = f.desktop.join("corrupt.lnk");
    fs::write(&corrupt, b"not a valid Shell link").unwrap();
    let url = f.desktop.join("site.url");
    fs::write(
        &url,
        b"[InternetShortcut]\r\nURL=https://example.invalid/\r\n",
    )
    .unwrap();
    let paths = [&a, &b, &folder, &env, &virtual_item, &corrupt, &url];
    let bytes: Vec<_> = paths.iter().map(|p| fs::read(p).unwrap()).collect();
    let scan = WindowsCatalog.scan(&f.desktop);
    assert_eq!(scan.state, DirectoryState::Ready);
    assert_eq!(
        status(&scan, &a),
        Some(ShortcutStatus::Available(target.clone()))
    );
    assert!(matches!(
        status(&scan, &b),
        Some(ShortcutStatus::Missing(_))
    ));
    assert_eq!(
        status(&scan, &folder),
        Some(ShortcutStatus::Available(f.outside.clone()))
    );
    assert!(
        matches!(status(&scan, &env), Some(ShortcutStatus::Available(_))),
        "{:?}",
        status(&scan, &env)
    );
    assert!(matches!(
        status(&scan, &virtual_item),
        Some(ShortcutStatus::Unverified(_))
    ));
    assert!(matches!(
        status(&scan, &corrupt),
        Some(ShortcutStatus::Unreadable(_))
    ));
    assert!(status(&scan, &url).is_none());
    assert!(
        scan.items
            .iter()
            .all(|i| i.availability == Availability::Available && i.metadata.identity.is_some())
    );
    for (p, bytes) in paths.into_iter().zip(bytes) {
        assert_eq!(fs::read(p).unwrap(), bytes);
    }
    assert_eq!(fs::read(&target).unwrap(), b"target content");
}
fn wait(
    feed: &CatalogFeed,
    receive: &mpsc::Receiver<()>,
    path: &Path,
    missing: bool,
) -> DirectorySnapshot {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(update) = feed.take_latest() {
            assert!(feed.is_current(&update));
            assert!(update.watch_errors.is_empty(), "{:?}", update.watch_errors);
            assert_eq!(
                update.snapshots.len(),
                1,
                "target directories must never become scan roots"
            );
            let scan = update.snapshots.into_iter().next().unwrap();
            if scan.items.iter().any(|i| {
                i.target.file_path() == Some(path)
                    && (if missing {
                        matches!(i.metadata.shortcut, Some(ShortcutStatus::Missing(_)))
                    } else {
                        matches!(i.metadata.shortcut, Some(ShortcutStatus::Available(_)))
                    })
            }) {
                return scan;
            }
        }
        assert!(
            Instant::now() < until,
            "target watcher did not reach missing={missing}"
        );
        let _ = receive.recv_timeout(Duration::from_millis(50));
    }
}
#[test]
fn native_dependency_watch_tracks_external_target_recreation_without_injecting_contents_or_idle_polling()
 {
    let _com = Apartment::new();
    let f = Fixture::new();
    let parent = f.outside.join("new-parent");
    let target = parent.join("目标.txt");
    let path = link(&f, "watched.lnk", &target.to_string_lossy());
    let link_bytes = fs::read(&path).unwrap();
    let (send, receive) = mpsc::sync_channel(32);
    let feed =
        CatalogFeed::start_with_catalog(vec![f.desktop.clone()], WindowsCatalog, move || {
            let _ = send.try_send(());
        })
        .unwrap();
    let initial = wait(&feed, &receive, &path, true);
    assert_eq!(initial.items.len(), 1);
    // Allow the one attach-and-rescan pass, then only external native events
    // cause updates. No feed.refresh() calls are used in this test.
    std::thread::sleep(Duration::from_millis(450));
    let _ = feed.take_latest();
    while receive.try_recv().is_ok() {}
    fs::create_dir(&parent).unwrap();
    fs::write(&target, b"first target").unwrap();
    assert_eq!(wait(&feed, &receive, &path, false).items.len(), 1);
    fs::remove_file(&target).unwrap();
    fs::remove_dir(&parent).unwrap();
    wait(&feed, &receive, &path, true);
    fs::create_dir(&parent).unwrap();
    fs::write(&target, b"second target").unwrap();
    wait(&feed, &receive, &path, false);
    std::thread::sleep(Duration::from_millis(500));
    let _ = feed.take_latest();
    while receive.try_recv().is_ok() {}
    assert!(
        receive.recv_timeout(Duration::from_millis(600)).is_err(),
        "stationary shortcuts must not be polled"
    );
    assert!(feed.take_latest().is_none());
    assert_eq!(fs::read(&path).unwrap(), link_bytes);
    assert_eq!(fs::read(&target).unwrap(), b"second target");
    let empty = f.root.join("other-root");
    fs::create_dir(&empty).unwrap();
    feed.set_roots(vec![empty.clone()]);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(update) = feed.take_latest() {
            if update.snapshots.first().is_some_and(|s| s.root == empty) {
                break;
            }
        }
        assert!(Instant::now() < until);
        let _ = receive.recv_timeout(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(450));
    let _ = feed.take_latest();
    while receive.try_recv().is_ok() {}
    fs::remove_file(&target).unwrap();
    assert!(
        receive.recv_timeout(Duration::from_millis(600)).is_err(),
        "obsolete shortcut dependencies retained after root replacement"
    );
}
