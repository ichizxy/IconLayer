#![cfg(windows)]
static RESOURCE_PROBE: std::sync::Mutex<()> = std::sync::Mutex::new(());
use desktop_organizer::{
    infrastructure::watch::CatalogFeed, platform::windows::diagnostics::process_handle_count,
};
use std::{
    fs,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[test]
fn repeated_refresh_does_not_duplicate_native_watch_handles() {
    let _probe = RESOURCE_PROBE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
    fs::create_dir_all(&base).unwrap();
    let path = base.join(format!(
        "watch-handles-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    let (send, receive) = mpsc::channel();
    let feed = CatalogFeed::start(vec![path.clone()], move || {
        let _ = send.send(());
    })
    .unwrap();
    receive.recv_timeout(Duration::from_secs(5)).unwrap();
    let before = process_handle_count().unwrap();
    for _ in 0..20 {
        feed.refresh();
        receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(feed.take_latest().unwrap().watch_errors.is_empty());
    }
    let after = process_handle_count().unwrap();
    assert!(
        after <= before + 2,
        "native handles grew {before} -> {after}"
    );
    drop(feed);
    let canonical = path.canonicalize().unwrap();
    assert!(canonical.starts_with(base.canonicalize().unwrap()));
    fs::remove_dir(&path).unwrap();
}

#[test]
fn shell_icons_have_premultiplied_pixels_and_release_native_resources() {
    let _probe = RESOURCE_PROBE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop/计划.txt");
    let probe = desktop_organizer::platform::windows::diagnostics::probe_file_icon(&path).unwrap();
    assert!(probe.nonempty);
    assert_eq!(probe.gdi_after, probe.gdi_before);
    assert_eq!(probe.user_after, probe.user_before);
}

#[test]
fn repeated_feed_shutdown_eventually_releases_native_watch_handles() {
    let _probe = RESOURCE_PROBE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop");
    let before = process_handle_count().unwrap();
    for _ in 0..12 {
        let (send, receive) = mpsc::channel();
        let feed = CatalogFeed::start(vec![path.clone()], move || {
            let _ = send.send(());
        })
        .unwrap();
        receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(feed.take_latest().unwrap().watch_errors.is_empty());
        drop(feed);
    }
    // notify shuts its backend down asynchronously. Test eventual reclamation,
    // not immediate destruction on the caller/UI thread.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let after = process_handle_count().unwrap();
        if after <= before + 2 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "native watch handles remained after shutdown: {before} -> {after}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
