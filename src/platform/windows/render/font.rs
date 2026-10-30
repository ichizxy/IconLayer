//! Read the user's icon-title font at logical 96 DPI without changing settings.
use windows_sys::Win32::{
    Graphics::Gdi::LOGFONTW,
    UI::{HiDpi::SystemParametersInfoForDpi, WindowsAndMessaging::SPI_GETICONTITLELOGFONT},
};

pub(super) struct Font {
    pub family: Vec<u16>,
    pub size: f32,
    pub weight: i32,
    pub italic: bool,
}
impl Default for Font {
    fn default() -> Self {
        let mut font = LOGFONTW::default();
        // SAFETY: a correctly sized writable LOGFONTW, no settings mutation.
        let read = unsafe {
            SystemParametersInfoForDpi(
                SPI_GETICONTITLELOGFONT,
                std::mem::size_of::<LOGFONTW>() as u32,
                (&mut font as *mut LOGFONTW).cast(),
                0,
                96,
            ) != 0
        };
        if read && font.lfFaceName[0] != 0 {
            let length = font.lfFaceName.iter().position(|c| *c == 0).unwrap_or(31);
            let mut family = font.lfFaceName[..length].to_vec();
            family.push(0);
            Self {
                family,
                size: font.lfHeight.unsigned_abs().clamp(8, 72) as f32,
                weight: font.lfWeight.clamp(1, 999),
                italic: font.lfItalic != 0,
            }
        } else {
            Self {
                family: "Segoe UI\0".encode_utf16().collect(),
                size: 12.,
                weight: 400,
                italic: false,
            }
        }
    }
}
