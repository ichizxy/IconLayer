use super::*;
use std::{
    ffi::OsString,
    fs::File,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
};
use windows::{Win32::Storage::FileSystem::*, core::PWSTR};

// Win32 CreateDirectory + reopen leaves a race with replacement and a leak
// on termination. Create the empty directory and lease it in one operation.
fn directory(parent: &Path, name: &str) -> AppResult<File> {
    #[repr(C)]
    struct Attributes {
        length: u32,
        root: HANDLE,
        name: *mut UNICODE_STRING,
        flags: u32,
        security: *mut std::ffi::c_void,
        qos: *mut std::ffi::c_void,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtCreateFile(
            out: *mut HANDLE,
            access: u32,
            attrs: *const Attributes,
            iosb: *mut [usize; 2],
            allocation: *const i64,
            attributes: u32,
            share: u32,
            disposition: u32,
            options: u32,
            ea: *const u8,
            size: u32,
        ) -> i32;
    }
    let root = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(parent)
        .map_err(|_| "B: directory parent")?;
    let mut buf: Vec<_> = name.encode_utf16().collect();
    let len = u16::try_from(buf.len() * 2).map_err(|_| "B: name")?;
    let mut label = UNICODE_STRING {
        Length: len,
        MaximumLength: len,
        Buffer: PWSTR(buf.as_mut_ptr()),
    };
    let attrs = Attributes {
        length: size_of::<Attributes>() as u32,
        root: HANDLE(root.as_raw_handle()),
        name: &mut label,
        flags: 0,
        security: std::ptr::null_mut(),
        qos: std::ptr::null_mut(),
    };
    let mut handle = HANDLE::default();
    // FILE_CREATE; FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_DELETE_ON_CLOSE
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            DELETE.0 | SYNCHRONIZE.0,
            &attrs,
            &mut [0; 2],
            std::ptr::null(),
            FILE_ATTRIBUTE_NORMAL.0,
            FILE_SHARE_READ.0,
            2,
            1 | 0x20 | 0x1000,
            std::ptr::null(),
            0,
        )
    };
    if status != 0 {
        println!(r#"{{"directory_status":"0x{status:08X}"}}"#);
        return Err("B: directory create".into());
    }
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

fn file(path: &Path) -> AppResult<File> {
    File::options()
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
        .open(path)
        .map_err(|_| "B: sample create".into())
}

fn query(owner: HWND, target: &str, items: &[OsString]) -> AppResult<()> {
    let (source, flags, context) = if items.is_empty() {
        (
            "desktop_folder_menu",
            CMF_NORMAL,
            shell::desktop_folder_menu(owner),
        )
    } else {
        ("context", CMF_ITEMMENU, shell::context(items, None, owner))
    };
    println!(
        r#"{{"target":"{target}","source":"{source}","bound":{},"items":{},"host":"B","presentation":"none","probe_invoke_calls":0}}"#,
        context.is_ok(),
        items.len()
    );
    let Ok(context) = context else { return Ok(()) };
    unsafe {
        let popup = CreatePopupMenu().map_err(|_| "B: CreatePopupMenu")?;
        let hr = context.QueryContextMenu(popup, 0, 1, 0x7fff, flags);
        let rows = GetMenuItemCount(Some(popup));
        let mut enabled = 0;
        let mut drawn = 0;
        let mut unknown = 0;
        for i in 0..rows {
            let mut info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_STATE | MIIM_FTYPE,
                ..Default::default()
            };
            if GetMenuItemInfoW(popup, i as u32, true, &mut info).is_err() {
                unknown += 1;
                continue;
            }
            if !info.fType.contains(MFT_SEPARATOR) && info.fState.0 & MFS_DISABLED.0 == 0 {
                enabled += 1
            }
            if info.fType.contains(MFT_OWNERDRAW) {
                drawn += 1
            }
        }
        println!(
            r#"{{"target":"{target}","query_hr":"0x{:08X}","root_rows":{rows},"enabled_nonseparator":{enabled},"owner_draw":{drawn},"unreadable":{unknown},"menu2":{},"menu3":{}}}"#,
            hr.0,
            context.cast::<IContextMenu2>().is_ok(),
            context.cast::<IContextMenu3>().is_ok()
        );
        DestroyMenu(popup).map_err(|_| "B: DestroyMenu")?;
    }
    Ok(())
}

fn ready(view: &IShellView, before: &Snapshot) -> AppResult<()> {
    let now = record("targets.ready", snapshot(view)).ok_or("B: snapshot")?;
    report_positions("targets.ready", &before.positions, &now.positions);
    verify!(
        now.empty_confirmed
            && now.state == before.state
            && before
                .positions
                .iter()
                .all(|(k, p)| now.positions.get(k) == Some(p))
    );
    Ok(())
}

fn samples(owner: HWND, view: &IShellView, before: &Snapshot) -> AppResult<()> {
    let desktop = PathBuf::from(shell::desktop_directory(false).map_err(|_| "B: desktop")?);
    let tmp = std::env::temp_dir().canonicalize().map_err(|_| "B: temp")?;
    verify!(!tmp.starts_with(desktop.canonicalize().map_err(|_| "B: desktop root")?));
    let tmp = std::env::temp_dir();
    let nonce = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|_| "B: nonce")?;
    let name = format!("IconLayer-B-{nonce:?}");
    let dir = desktop.join(&name);
    let a = desktop.join(format!("{name}.txt"));
    let b = tmp.join(format!("{name}.txt"));
    ready(view, before)?;
    check_samples(
        [dir.as_path(), a.as_path(), b.as_path()],
        || {
            let _leases = (directory(&desktop, &name)?, file(&a)?, file(&b)?);
            let folder = dir.as_os_str().to_owned();
            let first = a.as_os_str().to_owned();
            let second = b.as_os_str().to_owned();
            for (target, items) in [
                ("desktop_file", vec![first.clone()]),
                ("desktop_folder", vec![folder.clone()]),
                ("same_parent", vec![first.clone(), folder]),
                ("cross_parent", vec![first, second.clone()]),
                ("non_desktop", vec![second]),
            ] {
                ready(view, before)?;
                query(owner, target, &items)?;
            }
            Ok(())
        },
        sample_absent,
    )
}

pub(super) fn run(view: &IShellView, before: &Snapshot) -> AppResult<()> {
    verify!(before.empty_confirmed && before.state.2 & FWF_AUTOARRANGE.0 as u32 == 0);
    let owner = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
    }
    .map_err(|_| "B: owner")?;
    window("query_owner", owner);
    let result = (|| {
        query(owner, "background", &[])?;
        query(
            owner,
            "computer",
            &["::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into()],
        )?;
        let occupied = shell::recycle::occupied();
        println!(
            r#"{{"bin_occupied":{}}}"#,
            occupied.map_or("null".into(), |v| v.to_string())
        );
        query(
            owner,
            "bin",
            &[format!("::{{{CLSID_RecycleBin:?}}}").into()],
        )?;
        samples(owner, view, before)
    })();
    finish_query(result, unsafe { DestroyWindow(owner) })
}

fn finish_query(result: AppResult<()>, cleanup: WinResult<()>) -> AppResult<()> {
    let destroyed = record("targets.DestroyWindow", cleanup);
    result?;
    destroyed.ok_or_else(|| "B: owner cleanup".into())
}

#[test]
fn owner_cleanup_failure_preserves_query_error() {
    let failed = || Err(windows::core::Error::from(E_FAIL));
    assert_eq!(
        finish_query(Err("original".into()), failed()),
        Err("original".into())
    );
    assert_eq!(
        finish_query(Ok(()), failed()),
        Err("B: owner cleanup".into())
    );
    assert_eq!(finish_query(Ok(()), Ok(())), Ok(()));
}
