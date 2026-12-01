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
        Graphics::Imaging::CLSID_WICImagingFactory,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
            Ole::{OleInitialize, OleUninitialize},
        },
        UI::WindowsAndMessaging::*,
    },
    core::{Interface, PCWSTR, w},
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
    let blue = [255, 0, 0, 255];
    let red = [0, 0, 255, 255];
    write_ico(&first, blue)?;
    write_ico(&second, red)?;
    write_ico(&icon, blue)?;
    write_link(&link, &first)?;
    let wic = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let center = |image: &crate::desktop::Raster| {
        let pixel = ((image.height / 2) * image.width + (image.width / 2)) as usize * 4;
        let color: [u8; 4] = image.bytes[pixel..pixel + 4].try_into().unwrap();
        color
    };
    assert_eq!(
        center(&crate::shell::refreshed_icon(&icon, 32, &wic)?),
        blue
    );
    assert_eq!(
        center(&crate::shell::refreshed_icon(&link, 32, &wic)?),
        blue
    );

    let mut files = FileChanges::new(fixture.window)?;
    files.sync_roots([fixture.root.as_path()]);
    let mut changed = Changes::default();
    write_ico(&icon, red)?;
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
            center(&crate::shell::refreshed_icon(path, 32, &wic)?),
            red,
            "the exact notified icon must be re-extracted: {path:?}"
        );
    }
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
