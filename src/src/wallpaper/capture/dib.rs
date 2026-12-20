use windows::{
    Win32::{
        Foundation::{E_FAIL, HWND, RECT},
        Graphics::Gdi::*,
        Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
        UI::WindowsAndMessaging::PW_RENDERFULLCONTENT,
    },
    core::Result,
};

// Noncanonical high byte so an opaque frame can't contain the marker.
const UNWRITTEN: u32 = 0x57c3_d251;

#[cfg(test)]
#[derive(Default)]
pub(super) struct PrintSample {
    pub elapsed: std::time::Duration,
    pub printed: bool,
    pub unwritten: usize,
    pub uniform: bool,
    pub white: bool,
}

pub(super) struct Buffer {
    leaf: HWND,
    dc: HDC,
    dib: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    len: usize,
    #[cfg(test)]
    pub(super) sample: PrintSample,
}

impl Buffer {
    pub(super) fn new(leaf: HWND, rect: RECT) -> Result<Self> {
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let mut buffer = Self {
                leaf,
                dc: CreateCompatibleDC(None),
                dib,
                previous: HGDIOBJ::default(),
                bits: bits.cast(),
                len: (w * h) as usize,
                #[cfg(test)]
                sample: PrintSample::default(),
            };
            if buffer.dc.is_invalid() || bits.is_null() {
                return Err(E_FAIL.into());
            }
            buffer.previous = SelectObject(buffer.dc, dib.into());
            if buffer.previous.is_invalid() || !GdiFlush().as_bool() {
                return Err(E_FAIL.into());
            }
            // Top-down DWORD-aligned DIB, dimensions bounded by Desktop::new
            // and the selector's exact partition. No outstanding GDI writes.
            std::slice::from_raw_parts_mut(buffer.bits, buffer.len).fill(UNWRITTEN);
            Ok(buffer)
        }
    }

    pub(super) fn read(&mut self, reduce: impl FnOnce(&[u32]) -> bool) -> Result<bool> {
        #[cfg(test)]
        let start = std::time::Instant::now();
        let printed = unsafe {
            PrintWindow(self.leaf, self.dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool()
        };
        #[cfg(test)]
        {
            self.sample = PrintSample {
                elapsed: start.elapsed(),
                printed,
                ..Default::default()
            };
        }
        if !unsafe { GdiFlush().as_bool() } {
            return Err(E_FAIL.into());
        }
        // Never retain the raw image between calls. A successful PrintWindow
        // alone does not prove the player filled its entire surface.
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.bits, self.len) };
        let result = if !printed || !complete(pixels) {
            #[cfg(test)]
            {
                self.sample.unwritten = pixels.iter().filter(|&&p| p == UNWRITTEN).count();
                self.sample.uniform = pixels.iter().all(|&p| (p ^ pixels[0]) & 0x00ff_ffff == 0);
                self.sample.white = self.sample.uniform && pixels[0] & 0x00ff_ffff == 0x00ff_ffff;
            }
            Err(E_FAIL.into())
        } else {
            Ok(reduce(pixels))
        };
        pixels.fill(UNWRITTEN);
        result
    }
}

fn complete(pixels: &[u32]) -> bool {
    !pixels.contains(&UNWRITTEN) && pixels.iter().any(|&p| (p ^ pixels[0]) & 0x00ff_ffff != 0)
}

#[test]
fn reject_partial_and_alpha_only_prints() {
    assert!(!complete(&[0, 1, UNWRITTEN]));
    assert!(!complete(&[0, 0xff000000, 0]));
    assert!(!complete(&[UNWRITTEN; 8]));
    assert!(complete(&[0, 1, 0]));
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_invalid() {
                SelectObject(self.dc, self.previous);
            }
            if !self.dc.is_invalid() {
                let _ = DeleteDC(self.dc);
            }
            let _ = DeleteObject(self.dib.into());
        }
    }
}
