//! Offscreen WM_PRINT evidence from our own native controls. This never captures
//! another application or the desktop framebuffer, and is not a wallpaper test.
use super::*;
use std::io::Write;
mod alpha;

fn count(pixels: &[u32], width: i32, height: i32, rect: RECT, sentinel: u32) -> (usize, usize) {
    let mut changed = 0;
    let mut total = 0;
    for y in rect.top.max(0)..rect.bottom.min(height) {
        for x in rect.left.max(0)..rect.right.min(width) {
            total += 1;
            if pixels[(y * width + x) as usize] & 0xffffff != sentinel & 0xffffff {
                changed += 1;
            }
        }
    }
    (changed, total)
}
fn bmp(path: &Path, width: i32, height: i32, pixels: &[u32]) -> AppResult<()> {
    let size = (width * height * 4) as u32;
    let mut file = std::fs::File::create(path)?;
    file.write_all(b"BM")?;
    file.write_all(&(54 + size).to_le_bytes())?;
    file.write_all(&[0; 4])?;
    file.write_all(&54u32.to_le_bytes())?;
    file.write_all(&40u32.to_le_bytes())?;
    file.write_all(&width.to_le_bytes())?;
    file.write_all(&(-height).to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&32u16.to_le_bytes())?;
    file.write_all(&0u32.to_le_bytes())?;
    file.write_all(&size.to_le_bytes())?;
    file.write_all(&[0; 16])?;
    let bytes: Vec<_> = pixels
        .iter()
        .flat_map(|pixel| pixel.to_le_bytes())
        .collect();
    file.write_all(&bytes)?;
    Ok(())
}

pub(super) fn capture(
    window: HWND,
    view: &IFolderView,
    label: &str,
) -> AppResult<serde_json::Value> {
    let shell: IShellView = view.cast()?;
    unsafe {
        let list = FindWindowExW(
            Some(shell.GetWindow()?),
            None,
            windows::core::w!("SysListView32"),
            None,
        )?;
        let mut process = 0;
        GetWindowThreadProcessId(list, Some(&mut process));
        if process != std::process::id() {
            return Err("打印检查只能读取自己的控件".into());
        }
        let mut root = capture_window(window, list, label)?;
        root["layers"] = serde_json::json!({
            "view": capture_window(shell.GetWindow()?, list, &format!("{label}-view"))?,
            "list": capture_window(list, list, &format!("{label}-list"))?
        });
        Ok(root)
    }
}

fn capture_window(window: HWND, list: HWND, label: &str) -> AppResult<serde_json::Value> {
    use windows_sys::Win32::UI::Controls::LVM_GETITEMRECT;
    unsafe {
        let mut size = RECT::default();
        GetClientRect(window, &mut size)?;
        let mut surface = crate::platform::windows::bitmap::Bitmap::new(size.right, size.bottom)?;
        let sentinel = 0xffa04070u32;
        surface.pixels().fill(sentinel);
        SendMessageW(
            window,
            WM_PRINT,
            Some(WPARAM(surface.dc as usize)),
            Some(LPARAM(
                (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND) as isize,
            )),
        );
        windows_sys::Win32::Graphics::Gdi::GdiFlush();
        let mut item = RECT::default();
        if SendMessageW(
            list,
            LVM_GETITEMRECT,
            Some(WPARAM(0)),
            Some(LPARAM(&mut item as *mut _ as isize)),
        )
        .0 == 0
        {
            return Err("原生试验项目边界不可读".into());
        }
        let mut origin = POINT::default();
        if !windows::Win32::Graphics::Gdi::ClientToScreen(list, &mut origin).as_bool()
            || !windows::Win32::Graphics::Gdi::ScreenToClient(window, &mut origin).as_bool()
        {
            return Err(windows::core::Error::from_thread().into());
        }
        item.left += origin.x;
        item.right += origin.x;
        item.top += origin.y;
        item.bottom += origin.y;
        let mut client = RECT::default();
        GetClientRect(list, &mut client)?;
        let blank = RECT {
            left: origin.x + client.right - 80,
            top: origin.y + client.bottom - 80,
            right: origin.x + client.right - 16,
            bottom: origin.y + client.bottom - 16,
        };
        let pixels = surface.pixels();
        let all_alpha = alpha::analyze(
            pixels,
            size.right,
            size.bottom,
            RECT {
                left: 0,
                top: 0,
                right: size.right,
                bottom: size.bottom,
            },
        );
        let blank_alpha = alpha::analyze(pixels, size.right, size.bottom, blank);
        let item_alpha = alpha::analyze(pixels, size.right, size.bottom, item);
        let (icon_pixels, _) = count(pixels, size.right, size.bottom, item, sentinel);
        let mut distinct = std::collections::BTreeSet::new();
        for y in item.top.max(0)..item.bottom.min(size.bottom) {
            for x in item.left.max(0)..item.right.min(size.right) {
                distinct.insert(pixels[(y * size.right + x) as usize] & 0xffffff);
            }
        }
        let (blank_changed, blank_total) = count(pixels, size.right, size.bottom, blank, sentinel);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .join(format!(
                "native-filter-paint-{}-{label}.bmp",
                std::process::id()
            ));
        bmp(&path, size.right, size.bottom, pixels)?;
        Ok(
            serde_json::json!({"artifact":path,"method":"own native WM_PRINT, sentinel backdrop",
            "native_item_changed_pixels":icon_pixels,"blank_changed_pixels":blank_changed,"blank_sample_pixels":blank_total,
            "background_preserved":blank_total>0&&blank_changed==0,"native_content_printed":icon_pixels>0&&distinct.len()>3,
            "background_preserved_scope":"legacy RGB sentinel equality only; not alpha opacity or DWM transparency",
            "alpha_statistics":{"whole":all_alpha,"blank":blank_alpha,"first_item":item_alpha},
            "blank_all_zero_alpha":blank_alpha.pixels>0&&blank_alpha.zero_alpha==blank_alpha.pixels,
            "usable_as_premultiplied_surface":all_alpha.not_premultiplied==0,
            "native_item_distinct_colors":distinct.len(),
            "actual_composited_wallpaper":"not captured or verified"}),
        )
    }
}
