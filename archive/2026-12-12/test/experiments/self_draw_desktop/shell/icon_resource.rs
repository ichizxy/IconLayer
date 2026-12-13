//! Direct, read-only assets whose icon identity is already known by the caller.
use super::{Icon, alpha_mass, scaled_side, wide};
use crate::{Result, desktop::Raster};
use std::{cmp::Reverse, path::Path};
use windows::{
    Win32::{
        Foundation::{GENERIC_READ, SIZE},
        Graphics::Imaging::*,
        UI::WindowsAndMessaging::{CreateIconFromResourceEx, LR_DEFAULTCOLOR},
    },
    core::{Interface, PCWSTR},
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::*,
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IconScale {
    Standard,
    PixelCenters,
}

// Compare original pixels, not the requested output size or a scaled raster.
fn highest([width, height]: [u32; 2]) -> Reverse<(u64, u32)> {
    Reverse((u64::from(width) * u64::from(height), width.max(height)))
}

pub(super) fn ico(
    path: &Path,
    desired: SIZE,
    wic: &IWICImagingFactory,
    upsample: IconScale,
) -> Result<Raster> {
    let name = wide(path);
    let decoder = unsafe {
        wic.CreateDecoderFromFilename(
            PCWSTR(name.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?
    };
    if unsafe { decoder.GetContainerFormat()? } != GUID_ContainerFormatIco {
        return Err("文件不是 ICO 图标资源".into());
    }
    let mut frames = Vec::new();
    for index in 0..unsafe { decoder.GetFrameCount()? }.min(256) {
        let Ok(frame) = (unsafe { decoder.GetFrame(index) }) else {
            continue;
        };
        let (mut w, mut h) = (0, 0);
        if unsafe { frame.GetSize(&mut w, &mut h) }.is_ok() && valid_dimensions([w, h]) {
            frames.push(([w, h], frame));
        }
    }
    frames.sort_by_key(|(wh, _)| highest(*wh));
    best_raster(frames.len(), wic, desired, upsample, |i| {
        let (dimensions, frame) = &frames[i];
        Some(Source {
            dimensions: *dimensions,
            bitmap: frame.cast().ok()?,
            _icon: None,
        })
    })
    .ok_or_else(|| "ICO 没有可用图像".into())
}

pub(super) fn pe(
    path: &Path,
    index: i32,
    desired: SIZE,
    wic: &IWICImagingFactory,
) -> Result<Raster> {
    let image = PeResources::open(path).ok_or("无法读取图标资源文件")?;
    let group = image.group(index).ok_or("找不到指定的 PE 图标组")?;
    let mut frames = group_entries(group).ok_or("PE 图标组无效")?;
    frames.sort_by_key(|frame| highest(frame.dimensions));
    best_raster(frames.len(), wic, desired, IconScale::PixelCenters, |i| {
        let frame = &frames[i];
        let bits = image.bytes(frame.resource as usize as *const u16, RT_ICON)?;
        if resource_dimensions(bits) != Some(frame.dimensions) {
            return None;
        }
        decode_resource(bits, frame.dimensions, wic).ok()
    })
    .ok_or_else(|| "PE 图标组没有可用图像".into())
}

struct Source {
    dimensions: [u32; 2],
    bitmap: IWICBitmapSource,
    _icon: Option<Icon>,
}

fn best_raster(
    count: usize,
    wic: &IWICImagingFactory,
    desired: SIZE,
    upsample: IconScale,
    mut read: impl FnMut(usize) -> Option<Source>,
) -> Option<Raster> {
    for i in 0..count {
        let Some(frame) = read(i) else { continue };
        let Ok(raster) = fit(wic, &frame.bitmap, frame.dimensions, desired, upsample) else {
            continue;
        };
        if raster.alpha_bounds().is_none() {
            continue;
        }
        // A jumbo canvas is not higher resolution when it contains an exact
        // copy of a smaller frame tucked into the corner. Sparse originals
        // otherwise remain valid, with their complete transparent padding.
        if frame.dimensions[0].max(frame.dimensions[1]) == 256
            && alpha_mass(&raster) < u64::from(raster.width) * u64::from(raster.height) * 255 / 8
            && is_padded_copy(wic, &frame, (i + 1..count).filter_map(&mut read))
        {
            continue;
        }
        return Some(raster);
    }
    None
}

fn is_padded_copy(
    wic: &IWICImagingFactory,
    frame: &Source,
    smaller: impl Iterator<Item = Source>,
) -> bool {
    let Ok(large) = Raster::from_wic(wic, &frame.bitmap, None) else {
        return false;
    };
    let Some(a) = large.alpha_bounds() else {
        return false;
    };
    let (w, h) = (a.right - a.left, a.bottom - a.top);
    let (large_w, large_h) = (large.width as i32, large.height as i32);
    let near_x = a.left < large_w / 8 || large_w - a.right < large_w / 8;
    let near_y = a.top < large_h / 8 || large_h - a.bottom < large_h / 8;
    if !near_x || !near_y || w * 2 > large_w || h * 2 > large_h {
        return false;
    }
    smaller
        .filter(|other| {
            other.dimensions[0] * 2 <= large.width && other.dimensions[1] * 2 <= large.height
        })
        .any(|other| {
            let Ok(small) = Raster::from_wic(wic, &other.bitmap, None) else {
                return false;
            };
            let Some(b) = small.alpha_bounds() else {
                return false;
            };
            if (w, h) != (b.right - b.left, b.bottom - b.top) {
                return false;
            }
            (0..h as usize).all(|y| {
                let start =
                    |left, top, width| ((top as usize + y) * width as usize + left as usize) * 4;
                let original = start(a.left, a.top, large.width);
                let copy = start(b.left, b.top, small.width);
                large.bytes[original..original + w as usize * 4]
                    == small.bytes[copy..copy + w as usize * 4]
            })
        })
}

const RT_ICON: *const u16 = 3usize as *const u16;
const RT_GROUP_ICON: *const u16 = 14usize as *const u16;
const MAX_RESOURCE_BYTES: usize = 8 * 1024 * 1024;

struct PeResources(HMODULE);
impl PeResources {
    fn open(path: &Path) -> Option<Self> {
        let name = wide(path);
        // Data/image-resource mapping only: no initialization, target
        // execution or loading its imports. The absolute local file was
        // verified by the Shell adapter before entering this module.
        let handle = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
            )
        };
        if handle.is_null() {
            None
        } else {
            Some(Self(handle))
        }
    }

    fn group(&self, index: i32) -> Option<&[u8]> {
        if index < 0 {
            let id = u16::try_from(index.unsigned_abs()).ok()?;
            return self.bytes(id as usize as *const u16, RT_GROUP_ICON);
        }
        // Nonnegative indices are ordinals of RT_GROUP_ICON, not RT_ICON
        // member IDs. Copy the name if Windows returns a named group.
        enum Name {
            Id(u16),
            Text(Vec<u16>),
        }
        struct Query {
            remaining: u32,
            found: Option<Name>,
        }
        unsafe extern "system" fn name(
            _: HMODULE,
            _: *const u16,
            value: *const u16,
            context: isize,
        ) -> i32 {
            let query = unsafe { &mut *(context as *mut Query) };
            if query.remaining != 0 {
                query.remaining -= 1;
                return 1;
            }
            if (value as usize) <= u16::MAX.into() {
                query.found = Some(Name::Id(value as usize as u16));
            } else {
                // The resource API provides a NUL-terminated Win32 name.
                // Copy only while the callback's pointer remains valid.
                let end = (0..=u16::MAX as usize).find(|&i| unsafe { *value.add(i) } == 0);
                if let Some(end) = end {
                    query.found = Some(Name::Text(unsafe {
                        std::slice::from_raw_parts(value, end + 1).to_vec()
                    }));
                }
            }
            0
        }
        let mut query = Query {
            remaining: index as u32,
            found: None,
        };
        unsafe {
            EnumResourceNamesW(
                self.0,
                RT_GROUP_ICON,
                Some(name),
                std::ptr::from_mut(&mut query) as isize,
            );
        }
        match query.found? {
            Name::Id(id) => self.bytes(id as usize as *const u16, RT_GROUP_ICON),
            Name::Text(units) => self.bytes(units.as_ptr(), RT_GROUP_ICON),
        }
    }

    fn bytes(&self, name: *const u16, kind: *const u16) -> Option<&[u8]> {
        unsafe {
            let resource = FindResourceW(self.0, name, kind);
            if resource.is_null() {
                return None;
            }
            let size = SizeofResource(self.0, resource) as usize;
            if !(1..=MAX_RESOURCE_BYTES).contains(&size) {
                return None;
            }
            let memory = LoadResource(self.0, resource);
            if memory.is_null() {
                return None;
            }
            let bytes = LockResource(memory).cast::<u8>();
            (!bytes.is_null()).then(|| std::slice::from_raw_parts(bytes, size))
        }
    }
}
impl Drop for PeResources {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct GroupEntry {
    dimensions: [u32; 2],
    resource: u16,
}

fn group_entries(bytes: &[u8]) -> Option<Vec<GroupEntry>> {
    if bytes.get(..4)? != [0, 0, 1, 0] {
        return None;
    }
    let count = u16::from_le_bytes(bytes.get(4..6)?.try_into().ok()?) as usize;
    let edge = |n| if n == 0 { 256 } else { u32::from(n) };
    Some(
        bytes
            .get(6..6 + 14 * count)?
            .chunks_exact(14)
            .map(|entry| GroupEntry {
                dimensions: [edge(entry[0]), edge(entry[1])],
                resource: u16::from_le_bytes([entry[12], entry[13]]),
            })
            .collect(),
    )
}

fn valid_dimensions([width, height]: [u32; 2]) -> bool {
    (1..=256).contains(&width) && (1..=256).contains(&height)
}

fn resource_dimensions(bytes: &[u8]) -> Option<[u32; 2]> {
    let dimensions = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        if bytes.get(8..16)? != b"\0\0\0\x0dIHDR" {
            return None;
        }
        [
            u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?),
            u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?),
        ]
    } else {
        let header = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
        if header as usize > bytes.len() {
            return None;
        }
        let (width, doubled_height) = match header {
            12 => (
                u32::from(u16::from_le_bytes(bytes.get(4..6)?.try_into().ok()?)),
                u32::from(u16::from_le_bytes(bytes.get(6..8)?.try_into().ok()?)),
            ),
            40.. => (
                u32::try_from(i32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?)).ok()?,
                i32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?).unsigned_abs(),
            ),
            _ => return None,
        };
        if doubled_height % 2 != 0 {
            return None;
        }
        [width, doubled_height / 2]
    };
    valid_dimensions(dimensions).then_some(dimensions)
}

fn decode_resource(bits: &[u8], wh: [u32; 2], wic: &IWICImagingFactory) -> Result<Source> {
    // The HICON API requires DWORD-aligned bits. Supply real native
    // dimensions, never the destination size, so it cannot do the resample.
    let mut storage = vec![0u32; bits.len().div_ceil(4)];
    let aligned =
        unsafe { std::slice::from_raw_parts_mut(storage.as_mut_ptr().cast::<u8>(), bits.len()) };
    aligned.copy_from_slice(bits);
    let icon = Icon(unsafe {
        CreateIconFromResourceEx(
            aligned,
            true,
            0x0003_0000,
            wh[0] as i32,
            wh[1] as i32,
            LR_DEFAULTCOLOR,
        )?
    });
    let bitmap = unsafe { wic.CreateBitmapFromHICON(icon.0)? };
    let (mut width, mut height) = (0, 0);
    unsafe { bitmap.GetSize(&mut width, &mut height)? };
    if [width, height] != wh {
        return Err("PE 图标资源尺寸与解码结果不符".into());
    }
    Ok(Source {
        dimensions: wh,
        bitmap: bitmap.cast()?,
        _icon: Some(icon),
    })
}

fn fit(
    wic: &IWICImagingFactory,
    source: &IWICBitmapSource,
    [width, height]: [u32; 2],
    desired: SIZE,
    upsample: IconScale,
) -> Result<Raster> {
    let (target_w, target_h) = (desired.cx as u32, desired.cy as u32);
    let scaled =
        if u64::from(width) * u64::from(target_h) >= u64::from(height) * u64::from(target_w) {
            (target_w, scaled_side(height, width, target_w))
        } else {
            (scaled_side(width, height, target_h), target_h)
        };
    let image = if upsample == IconScale::PixelCenters && (scaled.0 > width || scaled.1 > height) {
        // A low-res shortcut must not inflate or shift transparent edges.
        scale_icon_centers(&Raster::from_wic(wic, source, None)?, scaled)
    } else {
        Raster::from_wic(
            wic,
            source,
            Some(SIZE {
                cx: scaled.0 as i32,
                cy: scaled.1 as i32,
            }),
        )?
    };
    if scaled == (target_w, target_h) {
        return Ok(image);
    }

    // Fit the entire frame, including any intentional transparent margins.
    let x = ((target_w - scaled.0) / 2) as usize;
    let y = ((target_h - scaled.1) / 2) as usize;
    let pitch = (target_w * 4) as usize;
    let mut bytes = vec![0; (target_h as usize) * pitch];
    for (row, source) in image
        .bytes
        .chunks_exact((scaled.0 * 4) as usize)
        .enumerate()
    {
        let offset = (y + row) * pitch + x * 4;
        bytes[offset..offset + source.len()].copy_from_slice(source);
    }
    Ok(Raster {
        width: target_w,
        height: target_h,
        bytes,
    })
}

fn scale_icon_centers(source: &Raster, (width, height): (u32, u32)) -> Raster {
    let sample = |pixel: u32, from: u32, to: u32| {
        ((u64::from(pixel) * 2 + 1) * u64::from(from) / (u64::from(to) * 2)) as usize
    };
    let mut bytes = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height {
        let row = sample(y, source.height, height) * source.width as usize;
        for x in 0..width {
            let i = (row + sample(x, source.width, width)) * 4;
            bytes.extend_from_slice(&source.bytes[i..i + 4]);
        }
    }
    Raster {
        width,
        height,
        bytes,
    }
}
