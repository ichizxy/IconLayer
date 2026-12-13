use super::*;
use crate::window::folder_icons::{self, FolderIcons};
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::Path,
    time::{Duration, Instant, SystemTime},
};
use windows::{
    Win32::{
        Foundation::ERROR_NOT_ENOUGH_QUOTA,
        Graphics::Imaging::CLSID_WICImagingFactory,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
            Ole::{OleInitialize, OleUninitialize},
        },
        UI::WindowsAndMessaging::*,
    },
    core::{HRESULT, Interface, PCWSTR, w},
};

struct Fixture {
    root: PathBuf,
    window: HWND,
}

impl Fixture {
    fn new() -> Result<Self> {
        let number = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "DesktopOrganizer-IconNotices-{}-{number}",
            std::process::id()
        ));
        unsafe { OleInitialize(None)? };
        let result = (|| -> Result<_> {
            let window = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!(""),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    None,
                    None,
                )?
            };
            if let Err(error) = fs::create_dir(&root) {
                unsafe {
                    let _ = DestroyWindow(window);
                }
                return Err(error.into());
            }
            Ok(Self { root, window })
        })();
        if result.is_err() {
            unsafe { OleUninitialize() };
        }
        result
    }

    fn wait(&self, mut check: impl FnMut(MSG) -> bool) -> Result<()> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, Some(self.window), 0, 0, PM_REMOVE).as_bool() } {
                if check(msg) {
                    return Ok(());
                }
            }
            if Instant::now() >= until {
                return Err("未收到自建文件夹通知".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for file in [
            "same.ico",
            "same.lnk",
            "first.ico",
            "second.ico",
            "folder/child",
            "old-folder/child",
            "waiting/child",
        ] {
            let _ = fs::remove_file(self.root.join(file));
        }
        for folder in ["folder", "old-folder", "waiting"] {
            let _ = fs::remove_dir(self.root.join(folder));
        }
        let _ = fs::remove_dir(&self.root);
        unsafe {
            let _ = DestroyWindow(self.window);
            OleUninitialize();
        }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[test]
fn recycle_contents_notification_refreshes_only_the_bin_icon() -> Result<()> {
    let fixture = Fixture::new()?;
    // Deliver an actual Shell folder notification, but only for our temporary
    // directory. No file needs to enter the user's real Recycle Bin.
    let name = wide(&fixture.root);
    let mut pidl = Pidl(std::ptr::null_mut());
    unsafe {
        SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut pidl.0, 0, None)?;
    }
    let inbox = ShellInbox::attach(fixture.window)?;
    let deliver = |message| -> Result<Changes> {
        let _watch = ShellChanges::register(fixture.window, pidl.0, message)?;
        unsafe {
            SHChangeNotify(
                SHCNE_UPDATEDIR,
                SHCNF_IDLIST | SHCNF_FLUSH,
                Some(pidl.0.cast()),
                None,
            );
        }
        let mut changes = Changes::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while changes.icons.is_empty() && Instant::now() < deadline {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, Some(fixture.window), 0, 0, PM_REMOVE).as_bool() }
            {
                unsafe {
                    DispatchMessageW(&msg);
                }
            }
            inbox.drain(&mut changes);
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(changes)
    };
    let changes = deliver(BIN_CONTENTS)?;
    assert_eq!(changes.icons, [PathBuf::from(recycle_bin::PATH)].into());
    assert!(!changes.catalogue && changes.rebind.is_empty());
    let desktop = deliver(SHELL)?;
    assert!(desktop.catalogue && desktop.icons.contains(&fixture.root));
    Ok(())
}

fn folder_notice(folders: &mut FolderIcons, msg: MSG, path: &Path) -> bool {
    if msg.message != folder_icons::CHANGED {
        return false;
    }
    let reported = folders.has_pending_notification(path);
    folders.changed();
    reported
}

fn write_ico(path: &Path, color: [u8; 4]) -> Result<()> {
    let size = 32u32;
    let image_size = 40 + size * size * 4 + size * 4;
    let mut data = vec![0, 0, 1, 0, 1, 0, size as u8, size as u8, 0, 0, 1, 0, 32, 0];
    data.extend(image_size.to_le_bytes());
    data.extend(22u32.to_le_bytes());
    data.extend(40u32.to_le_bytes());
    data.extend(size.to_le_bytes());
    data.extend((2 * size).to_le_bytes());
    data.extend([1, 0, 32, 0]);
    data.extend([0; 24]);
    for _ in 0..size * size {
        data.extend(color);
    }
    data.extend(vec![0; (size * 4) as usize]);
    fs::write(path, data)?;
    Ok(())
}

fn write_link(path: &Path, icon: &Path) -> Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let icon = wide(icon);
        link.SetPath(PCWSTR(icon.as_ptr()))?;
        link.SetIconLocation(PCWSTR(icon.as_ptr()), 0)?;
        let persist: IPersistFile = link.cast()?;
        let path = wide(path);
        persist.Save(PCWSTR(path.as_ptr()), true)?;
    }
    Ok(())
}

const BLUE: [u8; 4] = [255, 0, 0, 255];
const RED: [u8; 4] = [0, 0, 255, 255];

fn center(image: &crate::desktop::Raster) -> [u8; 4] {
    let pixel = ((image.height / 2) * image.width + (image.width / 2)) as usize * 4;
    image.bytes[pixel..pixel + 4].try_into().unwrap()
}

#[test]
fn shell_item_update_keeps_the_exact_target() {
    let path = PathBuf::from(r"C:\Desktop\same.ico");
    let mut changes = Changes::default();
    changes.shell_event(SHCNE_UPDATEITEM, [path.clone()]);
    assert_eq!(changes.icons, BTreeSet::from([path]));
    assert!(changes.rebind.is_empty());
}

#[test]
fn same_path_icon_and_shortcut_edits_emit_exact_notifications() -> Result<()> {
    let fixture = Fixture::new()?;
    let icon = fixture.root.join("same.ico");
    let link = fixture.root.join("same.lnk");
    let first = fixture.root.join("first.ico");
    let second = fixture.root.join("second.ico");
    let expected = BTreeSet::from([icon.clone(), link.clone()]);
    write_ico(&first, BLUE)?;
    write_ico(&second, RED)?;
    write_ico(&icon, BLUE)?;
    write_link(&link, &first)?;
    let wic = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    assert_eq!(center(&crate::shell::icon(&icon, 32, &wic)?), BLUE);
    assert_eq!(center(&crate::shell::icon(&link, 32, &wic)?), BLUE);

    let mut files = FileChanges::new(fixture.window)?;
    files.sync_roots([fixture.root.as_path()]);
    let mut changed = Changes::default();
    write_ico(&icon, RED)?;
    write_link(&link, &second)?;
    let delivery = fixture.wait(|msg| {
        if msg.message == FILES {
            files.read(&mut changed);
        }
        expected.is_subset(&changed.icons)
    });
    delivery.map_err(|error| {
        format!(
            "filesystem: {error}; received {:?}, expected {expected:?}, watched {:?}",
            changed.icons, files.roots
        )
    })?;
    for path in changed.icons.intersection(&expected) {
        assert_eq!(
            center(&crate::shell::icon(path, 32, &wic)?),
            RED,
            "the exact notified icon must be re-extracted: {path:?}"
        );
    }
    Ok(())
}

#[test]
fn full_message_queue_does_not_lose_a_real_file_notice() -> Result<()> {
    const FILL: u32 = WM_APP + 98;
    let fixture = Fixture::new()?;
    let path = fixture.root.join("same.ico");
    write_ico(&path, BLUE)?;
    let mut files = FileChanges::new(fixture.window)?;
    files.sync_roots([fixture.root.as_path()]);

    let count = (0..100_000)
        .find_map(|count| {
            let post = unsafe { PostMessageW(Some(fixture.window), FILL, WPARAM(0), LPARAM(0)) };
            post.err().map(|error| (count, error))
        })
        .ok_or("测试未能填满自己的消息队列")?;
    assert!(count.0 > 0);
    assert_eq!(
        count.1.code(),
        HRESULT::from_win32(ERROR_NOT_ENOUGH_QUOTA.0)
    );
    write_ico(&path, RED)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !files
        .inbox
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|pending| pending.icons.contains(&path))
    {
        if Instant::now() >= deadline {
            return Err("消息队列满时，真实文件通知未留在待消费队列".into());
        }
        // Do not pump until the watcher has processed this write.
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut msg = MSG::default();
    for _ in 0..count.0 {
        assert!(
            unsafe { PeekMessageW(&mut msg, Some(fixture.window), FILL, FILL, PM_REMOVE) }
                .as_bool()
        );
    }

    // No file wakeup was queued; the real WM_TIMER drives the same health
    // handler as the controller and retrieves the original pending path.
    let mut applied = None;
    let check = super::super::CHECK;
    assert_ne!(
        unsafe { SetTimer(Some(fixture.window), check, 10, None) },
        0
    );
    fixture.wait(|msg| {
        assert_ne!(msg.message, FILES);
        if msg.message == WM_TIMER && msg.wParam.0 == check {
            applied = Some(files.on_health_check(&mut Changes::default(), |pending| {
                assert!(
                    !pending.catalogue,
                    "in-place write does not change the catalogue"
                );
                assert!(pending.possible_filter_change.contains(&path));
                Ok(Some(false))
            }));
        }
        applied.is_some()
    })?;
    assert_eq!(applied.unwrap()?.unwrap().icons, BTreeSet::from([path]));
    let inbox = files.inbox.clone();
    drop(files);
    assert!(inbox.lock().unwrap().is_none(), "window delivery is closed");
    Ok(())
}

#[test]
fn mixed_file_and_directory_notifications_rebuild_with_fresh_art_once() -> Result<()> {
    let fixture = Fixture::new()?;
    let link = fixture.root.join("same.lnk");
    let first = fixture.root.join("first.ico");
    let second = fixture.root.join("second.ico");
    let removed = fixture.root.join("folder");
    let added = fixture.root.join("waiting");
    write_ico(&first, BLUE)?;
    write_ico(&second, RED)?;
    write_link(&link, &first)?;
    fs::create_dir(&removed)?;
    let catalogue = || -> std::io::Result<BTreeSet<PathBuf>> {
        fs::read_dir(&fixture.root)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect()
    };
    let mut entries = catalogue()?;
    let wic = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let mut retained_pixel = center(&crate::shell::icon(&link, 32, &wic)?);
    assert_eq!(retained_pixel, BLUE);

    let mut files = FileChanges::new(fixture.window)?;
    files.sync_roots([fixture.root.as_path()]);
    write_link(&link, &second)?;
    fs::remove_dir(&removed)?;
    fs::create_dir(&added)?;
    let mut pending = Changes::default();
    fixture.wait(|msg| {
        if msg.message == FILES {
            files.read(&mut pending);
        }
        pending.icons.contains(&link)
            && pending.rebind.contains(&removed)
            && pending.rebind.contains(&added)
    })?;

    assert!(
        files
            .on_health_check(&mut pending, |changes| {
                assert!(changes.catalogue);
                Ok(None)
            })?
            .is_none()
    );
    assert!(pending.icons.contains(&link));
    assert!(pending.rebind.contains(&removed) && pending.rebind.contains(&added));
    let mut image_reads = 0;
    let batch = files
        .on_health_check(&mut pending, |changes| {
            let next = catalogue()?;
            assert_eq!(entries.len(), next.len());
            assert!(
                changes.catalogue,
                "file notices detect equal-count directory churn"
            );
            if entries == next {
                return Ok(Some(false));
            }
            assert!(next.contains(&link));
            retained_pixel = center(&crate::shell::icon(&link, 32, &wic)?);
            image_reads += 1;
            entries = next;
            Ok(Some(true))
        })?
        .unwrap();
    assert!(batch.reloaded);
    assert!(batch.rebind.contains(&removed) && batch.rebind.contains(&added));
    assert!(
        batch.icons.is_empty(),
        "do not re-extract already reloaded icons"
    );
    assert!(entries.contains(&added) && !entries.contains(&removed));
    assert_eq!(retained_pixel, RED);
    assert_eq!(image_reads, 1);
    Ok(())
}

#[test]
fn replaced_and_temporarily_absent_folders_are_watched_again() -> Result<()> {
    let fixture = Fixture::new()?;
    let folder = fixture.root.join("folder");
    let waiting = fixture.root.join("waiting");
    let old = fixture.root.join("old-folder");
    fs::create_dir(&folder)?;
    let mut folders = FolderIcons::new(fixture.window);
    folders.sync([folder.clone(), waiting.clone()]);
    let mut roots = FileChanges::new(fixture.window)?;
    roots.sync_roots([fixture.root.as_path()]);
    fs::rename(&folder, &old)?;
    fs::create_dir(&folder)?;
    let mut changed = Changes::default();
    let result = fixture.wait(|msg| {
        if msg.message == FILES {
            roots.read(&mut changed);
        }
        changed.rebind.contains(&folder) && changed.rebind.contains(&old)
    });
    result.map_err(|error| format!("replacement parent: {error}; received {:?}, expected {folder:?} and {old:?}; watched {:?}", changed.rebind, roots.roots))?;
    folders.sync_rebinding([folder.clone(), waiting.clone()], &changed.rebind);
    fs::write(folder.join("child"), b"replacement")?;
    fixture
        .wait(|msg| folder_notice(&mut folders, msg, &folder))
        .map_err(|error| format!("replacement contents: {error}"))?;

    fs::create_dir(&waiting)?;
    fixture
        .wait(|msg| {
            if msg.message == WM_TIMER && msg.wParam.0 == folder_icons::TIMER {
                return folders.due().contains(&waiting);
            }
            if msg.message == folder_icons::CHANGED {
                folders.changed();
            }
            false
        })
        .map_err(|error| format!("initial watch retry: {error}"))?;
    fs::write(
        waiting.join("child"),
        b"watch recovered after initial failure",
    )?;
    fixture
        .wait(|msg| folder_notice(&mut folders, msg, &waiting))
        .map_err(|error| format!("retried watch contents: {error}"))?;
    Ok(())
}
