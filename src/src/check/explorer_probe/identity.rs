//! Real Shell child keys, synthetic coordinates. Never opens a desktop view.
use super::*;
use std::{fs, os::windows::fs::OpenOptionsExt, path::Path};
use windows::Win32::{
    Storage::FileSystem::FILE_SHARE_READ,
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
};

fn child_key(path: &Path) -> AppResult<Vec<u8>> {
    let full = shell::Pidl::new(path.as_os_str()).map_err(|_| "parse fixture")?;
    unsafe {
        verify!(!full.ptr().is_null());
        let child = ILFindLastID(full.ptr());
        verify!(!child.is_null());
        let len = ILGetSize(Some(child)) as usize;
        verify!(len > 2);
        Ok(std::slice::from_raw_parts(child.cast::<u8>(), len).to_vec())
    }
}

#[test]
#[ignore = "requires a Windows Shell provider that encodes file size in child PIDLs"]
fn resize_preserves_handle_but_changes_shell_key() -> AppResult<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|_| "COM")?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _com = Apartment;
    let dir = crate::fixture::fresh_dir("pidl").map_err(|_| "create fixture directory")?;
    let path = dir.join("sample.txt");
    // Deny delete/rename and other writers for the entire pair of parses.
    let keys = fs::File::options()
        .create_new(true)
        .write(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&path)
        .map_err(|_| String::from("create fixture"))
        .and_then(|file| {
            let result = (|| {
                let first = child_key(&path)?;
                file.set_len(4096).map_err(|_| "resize")?;
                file.sync_all().map_err(|_| "flush")?;
                verify!(file.metadata().map_err(|_| "metadata")?.len() == 4096);
                Ok((first, child_key(&path)?))
            })();
            drop(file);
            fs::remove_file(&path).map_err(|_| "remove fixture")?;
            result
        });
    fs::remove_dir(dir).map_err(|_| "remove fixture directory")?;
    let (first, second) = keys?;
    let original = Positions::from([(first, (0, 0))]);
    let resized = Positions::from([(second.clone(), (0, 0))]);
    let shifted = Positions::from([(second, (1, 0))]);
    let rekey = report_positions("resize_fixed_xy", &original, &resized);
    let movement = report_positions("fixed_key_shift_xy", &resized, &shifted);
    assert_eq!(
        (rekey.removed, rekey.added, rekey.moved, rekey.same_multiset),
        (1, 1, 0, true)
    );
    assert_eq!(
        (
            movement.removed,
            movement.added,
            movement.moved,
            movement.same_multiset
        ),
        (0, 0, 1, false)
    );
    assert_ne!(
        rekey.check_after("popup").unwrap_err(),
        movement.check_after("popup").unwrap_err()
    );
    Ok(())
}
