//! Read the aggregate Shell bin and the user's empty/full icon pair. Never
//! enumerate deleted filenames or change the bin or its configuration.
use super::*;
use windows::core::{PWSTR, w};
use windows_sys::Win32::{
    System::Registry::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER},
    UI::Shell::SHRegGetPathW,
};

pub(crate) const PATH: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

fn full() -> Option<bool> {
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.ok()?;
    Some(info.i64NumItems > 0)
}

pub(crate) fn configured_icon(full: bool, size: SIZE, wic: &IWICImagingFactory) -> Option<Raster> {
    let value = if full { w!("full") } else { w!("empty") };
    for (root, key) in [
        (
            HKEY_CURRENT_USER,
            w!(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon"
            ),
        ),
        (
            HKEY_CLASSES_ROOT,
            w!(r"CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon"),
        ),
    ] {
        // SHRegGetPath expands environment variables in Shell icon locations.
        let mut file = [0u16; 260];
        if unsafe { SHRegGetPathW(root, key.0, value.0, file.as_mut_ptr(), 0) } != 0 {
            continue;
        }
        let index = unsafe { PathParseIconLocationW(PWSTR(file.as_mut_ptr())) };
        let mut icon = Icon(HICON::default());
        if unsafe {
            SHDefExtractIconW(
                PCWSTR(file.as_ptr()),
                index,
                0,
                Some(&mut icon.0),
                None,
                size.cx as u32,
            )
        }
        .is_ok()
            && !icon.0.is_invalid()
        {
            let bitmap = unsafe { wic.CreateBitmapFromHICON(icon.0) }.ok()?;
            return Raster::from_wic(wic, &bitmap.cast().ok()?, Some(size)).ok();
        }
    }
    None
}

pub(super) fn current_icon(size: SIZE, wic: &IWICImagingFactory) -> Option<Raster> {
    configured_icon(full()?, size, wic)
}
