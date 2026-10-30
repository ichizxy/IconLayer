use super::{Result, host};
use std::{io::Write, path::Path};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Controls::LVM_GETITEMRECT, WindowsAndMessaging::*},
};

pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}
impl Picture {
    pub fn different(&self, other: &Self, rect: RECT) -> usize {
        let mut count = 0;
        for y in rect.top.max(0)..rect.bottom.min(self.height) {
            for x in rect.left.max(0)..rect.right.min(self.width) {
                let i = (y * self.width + x) as usize;
                count += usize::from((self.pixels[i] & 0xffffff) != (other.pixels[i] & 0xffffff));
            }
        }
        count
    }
    pub fn colors(&self, rect: RECT) -> usize {
        let mut values = std::collections::BTreeSet::new();
        for y in rect.top.max(0)..rect.bottom.min(self.height) {
            for x in rect.left.max(0)..rect.right.min(self.width) {
                values.insert(self.pixels[(y * self.width + x) as usize] & 0xffffff);
            }
        }
        values.len()
    }
    fn save(&self, path: &Path) -> Result<()> {
        let size = (self.width * self.height * 4) as u32;
        let mut f = std::fs::File::create(path)?;
        f.write_all(b"BM")?;
        f.write_all(&(54 + size).to_le_bytes())?;
        f.write_all(&[0; 4])?;
        f.write_all(&54u32.to_le_bytes())?;
        f.write_all(&40u32.to_le_bytes())?;
        f.write_all(&self.width.to_le_bytes())?;
        f.write_all(&(-self.height).to_le_bytes())?;
        f.write_all(&1u16.to_le_bytes())?;
        f.write_all(&32u16.to_le_bytes())?;
        f.write_all(&0u32.to_le_bytes())?;
        f.write_all(&size.to_le_bytes())?;
        f.write_all(&[0; 16])?;
        for p in &self.pixels {
            f.write_all(&p.to_le_bytes())?;
        }
        Ok(())
    }
}

pub fn rect(list: HWND, index: i32) -> Result<RECT> {
    host::own(list)?;
    let mut rect = RECT::default();
    if unsafe {
        SendMessageW(
            list,
            LVM_GETITEMRECT,
            Some(WPARAM(index as usize)),
            Some(LPARAM(&mut rect as *mut _ as isize)),
        )
    }
    .0 == 0
    {
        return Err("Unable to get native item bounds".into());
    }
    Ok(rect)
}

pub fn print(window: HWND, path: &Path) -> Result<Picture> {
    host::own(window)?;
    unsafe {
        let mut rect = RECT::default();
        GetClientRect(window, &mut rect)?;
        let width = rect.right;
        let height = rect.bottom;
        if width <= 0 || height <= 0 {
            return Err("Empty print surface".into());
        }
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("CreateCompatibleDC failed".into());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) => bitmap,
            Err(e) => {
                let _ = DeleteDC(dc);
                return Err(e.into());
            }
        };
        let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (width * height) as usize);
        pixels.fill(0xff102030);
        SendMessageW(
            window,
            WM_PRINT,
            Some(WPARAM(dc.0 as usize)),
            Some(LPARAM((PRF_CLIENT | PRF_ERASEBKGND) as isize)),
        );
        let _ = GdiFlush();
        let picture = Picture {
            width,
            height,
            pixels: pixels.to_vec(),
        };
        SelectObject(dc, previous);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(dc);
        picture.save(path)?;
        Ok(picture)
    }
}
