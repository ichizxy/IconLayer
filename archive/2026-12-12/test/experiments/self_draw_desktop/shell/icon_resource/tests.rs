use super::*;
use crate::{
    badge_settings::{Appearances, BadgeMode},
    shell::icon_with_appearance,
};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    System::{Com::*, Ole::*},
    UI::Shell::{IShellLinkW, ShellLink},
};

const SCALES: [(u32, i32); 4] = [(96, 49), (120, 61), (144, 74), (192, 98)];
const LOW: [u8; 4] = [0, 0, 255, 255];
const HIGH: [u8; 4] = [255, 0, 0, 255];
const SECOND: [u8; 4] = [0, 255, 0, 255];

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "desktop-icon-frames-{}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&root)?;
        Ok(Self(root))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(files) = fs::read_dir(&self.0) {
            for file in files.flatten() {
                let _ = fs::remove_file(file.path());
            }
        }
        let _ = fs::remove_dir(&self.0);
    }
}

struct Apartment(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);
impl Apartment {
    fn new() -> Result<Self> {
        use windows_sys::Win32::UI::HiDpi::*;
        let prior =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if prior.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        if let Err(error) = unsafe { OleInitialize(None) } {
            unsafe {
                SetThreadDpiAwarenessContext(prior);
            }
            return Err(error.into());
        }
        Ok(Self(prior))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            OleUninitialize();
            windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(self.0);
        }
    }
}

fn wic() -> Result<IWICImagingFactory> {
    Ok(unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? })
}

struct Asset {
    dimensions: [u32; 2],
    bits: Vec<u8>,
}
impl Asset {
    fn solid(width: u32, height: u32, px: [u8; 4]) -> Self {
        Self::draw(width, height, |_, _| px)
    }
    fn draw(width: u32, height: u32, pixels: impl Fn(u32, u32) -> [u8; 4]) -> Self {
        let mut bits = Vec::new();
        bits.extend(40u32.to_le_bytes());
        bits.extend(width.to_le_bytes());
        bits.extend((height * 2).to_le_bytes());
        bits.extend([1, 0, 32, 0]);
        bits.extend([0; 24]);
        let stride = (width.div_ceil(32) * 4) as usize;
        let mut mask = vec![0; stride * height as usize];
        for (row, y) in (0..height).rev().enumerate() {
            for x in 0..width {
                let pixel = pixels(x, y);
                bits.extend(pixel);
                if pixel[3] == 0 {
                    mask[row * stride + x as usize / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        bits.extend(mask);
        Self {
            dimensions: [width, height],
            bits,
        }
    }
    fn entry(&self, output: &mut Vec<u8>) {
        output.extend([
            self.dimensions[0] as u8,
            self.dimensions[1] as u8,
            0,
            0,
            1,
            0,
            32,
            0,
        ]);
        output.extend((self.bits.len() as u32).to_le_bytes());
    }
}

fn write_ico(path: &Path, frames: &[Asset]) -> Result<()> {
    let mut output = vec![0, 0, 1, 0];
    output.extend((frames.len() as u16).to_le_bytes());
    let mut offset = (6 + 16 * frames.len()) as u32;
    for frame in frames {
        frame.entry(&mut output);
        output.extend(offset.to_le_bytes());
        offset += frame.bits.len() as u32;
    }
    for frame in frames {
        output.extend(&frame.bits);
    }
    Ok(fs::write(path, output)?)
}

fn write_pe(path: &Path, groups: &[(u16, &[Asset])]) -> Result<()> {
    use windows_sys::Win32::Foundation::HANDLE;
    struct Update(HANDLE);
    impl Drop for Update {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    EndUpdateResourceW(self.0, 1);
                }
            }
        }
    }
    fs::copy(std::env::current_exe()?, path)?;
    let filename = wide(path);
    let mut update = Update(unsafe { BeginUpdateResourceW(filename.as_ptr(), 1) });
    if update.0.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    let put = |kind, id: u16, bytes: &[u8]| -> Result<()> {
        let result = unsafe {
            UpdateResourceW(
                update.0,
                kind,
                id as usize as *const u16,
                0,
                bytes.as_ptr().cast(),
                bytes.len() as u32,
            )
        };
        if result == 0 {
            Err(std::io::Error::last_os_error().into())
        } else {
            Ok(())
        }
    };
    let mut resource = 1u16;
    for (id, frames) in groups {
        let mut output = vec![0, 0, 1, 0];
        output.extend((frames.len() as u16).to_le_bytes());
        for frame in *frames {
            frame.entry(&mut output);
            output.extend(resource.to_le_bytes());
            put(RT_ICON, resource, &frame.bits)?;
            resource += 1;
        }
        put(RT_GROUP_ICON, *id, &output)?;
    }
    let handle = std::mem::take(&mut update.0);
    if unsafe { EndUpdateResourceW(handle, 0) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

fn link(path: &Path, artwork: &Path, index: i32) -> Result<()> {
    let target = wide(&std::env::current_exe()?);
    let artwork = wide(artwork);
    let name = wide(path);
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(target.as_ptr()))?;
        link.SetIconLocation(PCWSTR(artwork.as_ptr()), index)?;
        link.cast::<IPersistFile>()?
            .Save(PCWSTR(name.as_ptr()), true)?;
    }
    Ok(())
}

fn center(image: &Raster) -> [u8; 4] {
    let index = ((image.height / 2 * image.width + image.width / 2) * 4) as usize;
    image.bytes[index..index + 4].try_into().unwrap()
}

fn desired(edge: i32) -> SIZE {
    SIZE { cx: edge, cy: edge }
}

#[test]
fn ico_uses_highest_frame_even_with_an_exact_small_frame() -> Result<()> {
    let _apartment = Apartment::new()?;
    let wic = wic()?;
    let fixture = Fixture::new()?;
    let stem = fixture.0.join("multi.ico");
    let mut images: Vec<_> = SCALES
        .iter()
        .map(|&(_, e)| Asset::solid(e as u32, e as u32, LOW))
        .collect();
    images.push(Asset::solid(256, 128, HIGH));
    write_ico(&stem, &images)?;
    let link_path = fixture.0.join("multi.lnk");
    link(&link_path, &stem, 0)?;
    for (dpi, edge) in SCALES {
        for path in [&stem, &link_path] {
            let raster = icon_with_appearance(
                path,
                edge,
                &wic,
                Appearances {
                    arrow: BadgeMode::Hide,
                    shield: BadgeMode::Hide,
                },
            )?;
            assert_eq!(
                center(&raster),
                HIGH,
                "{dpi} DPI: {:?} should use 256×128",
                path.extension()
            );
            assert_eq!((raster.width, raster.height), (edge as u32, edge as u32));
            let bounds = raster.alpha_bounds().unwrap();
            assert_eq!(bounds.right - bounds.left, edge);
            assert!((bounds.bottom - bounds.top - edge / 2).abs() <= 1);
            assert!(
                bounds.top > 0,
                "a rectangular icon remains centered, not stretched"
            );
        }
    }
    Ok(())
}

#[test]
fn pe_uses_highest_valid_frame_and_preserves_explicit_group_indices() -> Result<()> {
    let _apartment = Apartment::new()?;
    let wic = wic()?;
    let fixture = Fixture::new()?;
    let stem = fixture.0.join("icons.exe");
    let mut truncated = Asset::solid(256, 256, LOW);
    truncated.bits.truncate(11);
    write_pe(
        &stem,
        &[
            (
                101,
                &[
                    Asset::solid(48, 48, LOW),
                    Asset::solid(256, 128, HIGH),
                    truncated,
                ],
            ),
            (
                303,
                &[Asset::solid(48, 48, LOW), Asset::solid(128, 128, SECOND)],
            ),
        ],
    )?;
    for (index, color) in [(0, HIGH), (-101, HIGH), (1, SECOND), (-303, SECOND)] {
        let path = fixture.0.join(format!("index-{index}.lnk"));
        link(&path, &stem, index)?;
        for (dpi, edge) in SCALES {
            let raster = pe(&stem, index, desired(edge), &wic)?;
            assert_eq!(
                center(&raster),
                color,
                "raw selected group {index}, {dpi} DPI"
            );
            let shell = icon_with_appearance(
                &path,
                edge,
                &wic,
                Appearances {
                    arrow: BadgeMode::Hide,
                    shield: BadgeMode::Hide,
                },
            )?;
            assert!(
                shell.bytes == raster.bytes,
                "production shortcut group {index}, {dpi} DPI"
            );
        }
    }
    assert!(pe(&stem, 2, desired(74), &wic).is_err());
    assert!(pe(&stem, -404, desired(74), &wic).is_err());
    let unavailable = fixture.0.join("missing-resource.lnk");
    link(&unavailable, &fixture.0.join("missing.exe"), 0)?;
    assert!(crate::shell::explicit_shortcut_body(&unavailable, desired(74), &wic).is_none());
    let fallback = icon_with_appearance(
        &unavailable,
        74,
        &wic,
        Appearances {
            arrow: BadgeMode::Hide,
            shield: BadgeMode::Hide,
        },
    )?;
    assert!(fallback.alpha_bounds().is_some());
    Ok(())
}

#[test]
fn duplicated_corner_padding_does_not_beat_real_detail_or_trim_sparse_art() -> Result<()> {
    let _apartment = Apartment::new()?;
    let wic = wic()?;
    let fixture = Fixture::new()?;
    let duplicate = Asset::draw(256, 256, |x, y| if x < 32 && y < 32 { LOW } else { [0; 4] });
    let transparent = Asset::solid(256, 256, [0; 4]);
    let stem = fixture.0.join("padded.ico");
    write_ico(
        &stem,
        &[
            Asset::solid(32, 32, LOW),
            duplicate,
            transparent,
            Asset::solid(128, 128, HIGH),
        ],
    )?;
    let sparse = fixture.0.join("sparse.ico");
    let mark = |n: u32, color| {
        Asset::draw(n, n, |x, y| {
            if (3 * n / 8..5 * n / 8).contains(&x) && (3 * n / 8..5 * n / 8).contains(&y) {
                color
            } else {
                [0; 4]
            }
        })
    };
    write_ico(&sparse, &[mark(32, LOW), mark(256, HIGH)])?;
    for (dpi, edge) in SCALES {
        let raster = ico(&stem, desired(edge), &wic, IconScale::Standard)?;
        assert_eq!(
            center(&raster),
            HIGH,
            "the copied corner is not HD, {dpi} DPI"
        );
        let raster = ico(&sparse, desired(edge), &wic, IconScale::Standard)?;
        assert_eq!(center(&raster), HIGH);
        let bounds = raster.alpha_bounds().unwrap();
        assert!(bounds.right - bounds.left <= edge / 3 && bounds.left >= edge / 4);
    }
    Ok(())
}
