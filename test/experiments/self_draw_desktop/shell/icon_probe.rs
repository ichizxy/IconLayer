//! Only creates and extracts disposable ICO / LNK fixtures. No activation,
//! interactive window, desktop write, elevation, or cache reset.
use super::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};

const EDGE: i32 = 74;
const BG: [u8; 3] = [64, 48, 32];
const INK: [u8; 4] = [24, 40, 231, 255];

fn report_root() -> Result<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("test")
        .join("output")
        .join("self-draw-desktop")
        .join("icon-check");
    for part in root.ancestors() {
        use std::os::windows::fs::MetadataExt;
        match fs::symlink_metadata(part) {
            Ok(m) if m.file_attributes() & 0x400 != 0 => {
                return Err("output path is a reparse point".into());
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    fs::create_dir_all(&root)?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let child = root.join(format!("sample-{}-{nonce}", std::process::id()));
    fs::create_dir(&child)?;
    Ok(child)
}

/// Writes DIB-backed ICO frames with independent alpha and AND masks.
fn ico(path: &Path, shapes: &[(u16, u16)], sparse: bool, baked: bool) -> Result<()> {
    let mut output = fs::File::create_new(path)?;
    output.write_all(&[0, 0, 1, 0])?;
    output.write_all(&(shapes.len() as u16).to_le_bytes())?;
    let mut offset = 6 + 16 * shapes.len() as u32;
    let mut frames = Vec::new();
    for &(width, height) in shapes {
        let (w, h) = (usize::from(width), usize::from(height));
        let (lo, hi) = if sparse { (3, 5) } else { (1, 7) };
        let stride = w.div_ceil(32) * 4;
        let mut image = Vec::new();
        image.extend(40u32.to_le_bytes());
        image.extend(u32::from(width).to_le_bytes());
        image.extend((u32::from(height) * 2).to_le_bytes());
        image.extend(1u16.to_le_bytes());
        image.extend(32u16.to_le_bytes());
        image.extend([0; 24]);
        let mut mask = vec![0; stride * h];
        for y in 0..h {
            for x in 0..w {
                let colored =
                    (lo * w / 8..hi * w / 8).contains(&x) && (lo * h / 8..hi * h / 8).contains(&y);
                let mark = baked && x >= w * 3 / 4 && y < h / 4;
                image.extend(if mark {
                    if x % 3 == 0 {
                        [220, 120, 23, 255]
                    } else {
                        [25, 190, 250, 255]
                    }
                } else if colored {
                    INK
                } else {
                    [0; 4]
                });
                if !colored && !mark {
                    mask[y * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        image.extend(mask);
        output.write_all(&[width as u8, height as u8, 0, 0, 1, 0, 32, 0])?;
        output.write_all(&(image.len() as u32).to_le_bytes())?;
        output.write_all(&offset.to_le_bytes())?;
        offset += image.len() as u32;
        frames.push(image);
    }
    for image in frames {
        output.write_all(&image)?;
    }
    Ok(())
}

fn link(path: &Path, program: &Path, graphic: &Path, elevated: bool) -> Result<u32> {
    unsafe {
        let value: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let exe = wide(program);
        let resource = wide(graphic);
        let path = wide(path);
        value.SetPath(PCWSTR(exe.as_ptr()))?;
        value.SetIconLocation(PCWSTR(resource.as_ptr()), 0)?;
        if elevated {
            let data: IShellLinkDataList = value.cast()?;
            data.SetFlags(data.GetFlags()? | SLDF_RUNAS_USER.0 as u32)?;
        }
        let persist: IPersistFile = value.cast()?;
        persist.Save(PCWSTR(path.as_ptr()), true)?;
        let read: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let persist: IPersistFile = read.cast()?;
        persist.Load(PCWSTR(path.as_ptr()), STGM_READ)?;
        Ok(read.cast::<IShellLinkDataList>()?.GetFlags()?)
    }
}

fn art(raster: &Raster) -> Value {
    let mut bounds = [raster.width, raster.height, 0, 0];
    let mut pixels = 0;
    for (index, p) in raster.bytes.chunks_exact(4).enumerate() {
        if p[3] > 32
            && u16::from(p[2]) > 2 * u16::from(p[1])
            && u16::from(p[2]) > 2 * u16::from(p[0])
        {
            let x = (index as u32) % raster.width;
            let y = (index as u32) / raster.width;
            bounds = [
                bounds[0].min(x),
                bounds[1].min(y),
                bounds[2].max(x + 1),
                bounds[3].max(y + 1),
            ];
            pixels += 1;
        }
    }
    json!({"width":raster.width,"height":raster.height,"art_bounds":(pixels>0).then_some(bounds),"art_pixels":pixels,
        "alpha_bounds":raster.alpha_bounds().map(|r| [r.left,r.top,r.right,r.bottom])})
}

fn native_icons(path: &Path, factory: &IWICImagingFactory) -> Result<(Value, Vec<Raster>)> {
    let file = wide(path);
    let copy = |i: HICON, size: Option<SIZE>| -> Result<Raster> {
        let guard = Icon(i);
        let bitmap = unsafe { factory.CreateBitmapFromHICON(guard.0)? };
        Raster::from_wic(factory, &bitmap.cast()?, size)
    };
    let mut info = SHFILEINFOW::default();
    let desired = Some(SIZE { cx: EDGE, cy: EDGE });
    if unsafe {
        SHGetFileInfoW(
            PCWSTR(file.as_ptr()),
            Default::default(),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON
                | SHGFI_SYSICONINDEX
                | SHGFI_ADDOVERLAYS
                | SHGFI_LINKOVERLAY
                | SHGFI_OVERLAYINDEX,
        )
    } == 0
    {
        return Err("failed to read shell overlay and image index".into());
    }
    let mask = (info.iIcon as u32 >> 24) & 0xf;
    let index = info.iIcon & 0xffffff;
    let combined = copy(info.hIcon, desired)?;
    let mut metrics = Vec::new();
    let mut sources = Vec::new();
    for kind in [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE, SHIL_JUMBO] {
        let list = unsafe { SHGetImageList::<IImageList>(kind as i32)? };
        let (mut width, mut height) = (0, 0);
        unsafe {
            list.GetIconSize(&mut width, &mut height)?;
        }
        let original = copy(unsafe { list.GetIcon(index, ILD_TRANSPARENT.0)? }, None)?;
        let resized = copy(unsafe { list.GetIcon(index, ILD_TRANSPARENT.0)? }, desired)?;
        metrics.push(json!({"kind":kind,"reported":[width,height],"raw":art(&original),"scaled_to_74":art(&resized)}));
        sources.push(resized);
    }
    let flags = elevated_icon_flags(path);
    Ok((
        json!({"overlay_index":mask,"check_shield_flags":flags,
        "requires_uac_stamp":flags.map(|f| f & GIL_SHIELD != 0), "native_large_composed":art(&combined),
        "shell_image_lists":metrics}),
        sources,
    ))
}

fn differences(base: &Raster, candidate: &Raster) -> [usize; 4] {
    let mut counts = [0; 4];
    for (index, (a, b)) in base
        .bytes
        .chunks_exact(4)
        .zip(candidate.bytes.chunks_exact(4))
        .enumerate()
    {
        if a != b {
            let right = index % base.width as usize >= base.width as usize / 2;
            let lower = index / base.width as usize >= base.height as usize / 2;
            counts[usize::from(lower) * 2 + usize::from(right)] += 1;
        }
    }
    counts
}

fn badge_matrix(root: &Path, factory: &IWICImagingFactory) -> Result<Value> {
    use BadgeMode::*;
    let mut rows = Vec::new();
    let mut result = Vec::new();
    for (name, marked) in [("multi", false), ("multi-runas", true)] {
        let path = root.join(format!("{name}.lnk"));
        let base = icon_with_appearance(
            &path,
            EDGE,
            factory,
            Appearances {
                arrow: Hide,
                shield: Hide,
            },
        )?;
        let shell_shield = elevated_icon_flags(&path)
            .is_some_and(|flags| flags & GIL_SHIELD != 0 && flags & GIL_FORCENOSHIELD == 0);
        let shell_arrow = {
            let mut info = SHFILEINFOW::default();
            let name = wide(&path);
            unsafe {
                if SHGetFileInfoW(
                    PCWSTR(name.as_ptr()),
                    Default::default(),
                    Some(&mut info),
                    std::mem::size_of::<SHFILEINFOW>() as u32,
                    SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_ADDOVERLAYS | SHGFI_OVERLAYINDEX,
                ) == 0
                {
                    return Err("fixture image not available".into());
                }
                let _handle = Icon(info.hIcon);
                let index = SHGetIconOverlayIndexW(PCWSTR::null(), IDO_SHGIOI_LINK as i32);
                index > 0 && (info.iIcon as u32 >> 24) & 0xf == index as u32
            }
        };
        let mut tiles = Vec::new();
        for arrow in [System, Hide, Show] {
            for shield in [System, Hide, Show] {
                let drawn =
                    icon_with_appearance(&path, EDGE, factory, Appearances { arrow, shield })?;
                let diff = differences(&base, &drawn);
                let expect_left = arrow == Show || arrow == System && shell_arrow;
                let expect_right = shield != Hide && (shell_shield || shield == Show && marked);
                assert_eq!([diff[0], diff[1]], [0, 0], "upper artwork changed");
                assert_eq!(
                    diff[2] > 0,
                    expect_left,
                    "{name}: {arrow:?}/{shield:?}: {diff:?}"
                );
                assert_eq!(
                    diff[3] > 0,
                    expect_right,
                    "{name}: {arrow:?}/{shield:?}: {diff:?}"
                );
                result.push(
                    json!({"case":name,"arrow":format!("{arrow:?}").to_lowercase(),
                "shield":format!("{shield:?}").to_lowercase(),"changed_pixels_tl_tr_bl_br":diff}),
                );
                tiles.push(drawn);
            }
        }
        rows.push(tiles);
    }
    bmp(&root.join("badge-matrix.bmp"), &rows)?;
    let text = root.join("ordinary-no-badge.txt");
    fs::write(&text, "Never opened by this test")?;
    let baked = root.join("baked-corner.ico");
    ico(&baked, &[(256, 256)], false, true)?;
    for path in [text, baked] {
        let base = icon_with_appearance(
            &path,
            EDGE,
            factory,
            Appearances {
                arrow: Hide,
                shield: Hide,
            },
        )?;
        let shown = icon_with_appearance(
            &path,
            EDGE,
            factory,
            Appearances {
                arrow: Show,
                shield: Show,
            },
        )?;
        let diff = differences(&base, &shown);
        assert_eq!(diff, [0; 4], "ordinary artwork must be left alone");
        result.push(json!({"case":path.file_name().unwrap().to_string_lossy(),"changed_pixels_tl_tr_bl_br":diff}));
    }
    Ok(json!(result))
}

fn bmp(path: &Path, rows: &[Vec<Raster>]) -> Result<()> {
    let width = EDGE as usize * rows.iter().map(Vec::len).max().unwrap();
    let height = EDGE as usize * rows.len();
    let len = (width * height * 4) as u32;
    let mut out = fs::File::create_new(path)?;
    out.write_all(b"BM")?;
    for value in [54 + len, 0, 54, 40, width as u32, (-(height as i32)) as u32] {
        out.write_all(&value.to_le_bytes())?;
    }
    out.write_all(&[1, 0, 32, 0])?;
    out.write_all(&[0; 24])?;
    let mut pixels = vec![0u8; len as usize];
    for (row, images) in rows.iter().enumerate() {
        for y in 0..EDGE as usize {
            for col in 0..width / EDGE as usize {
                for x in 0..EDGE as usize {
                    let sample = images
                        .get(col)
                        .map(|r| &r.bytes[(y * EDGE as usize + x) * 4..][..4])
                        .unwrap_or(&[0; 4]);
                    let dest = ((row * EDGE as usize + y) * width + col * EDGE as usize + x) * 4;
                    for c in 0..3 {
                        pixels[dest + c] = (u16::from(sample[c])
                            + (u16::from(BG[c]) * (255 - u16::from(sample[3])) + 127) / 255)
                            .min(255) as u8;
                    }
                }
            }
        }
    }
    out.write_all(&pixels)?;
    Ok(())
}

#[test]
#[ignore = "standalone shell extraction report for disposable local icon fixtures"]
fn measure_icon_sources_without_opening_any_file() -> Result<()> {
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
        OleInitialize(None)?;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                OleUninitialize();
            }
        }
    }
    let _ole = Apartment;
    let location = report_root()?;
    let fixture_exe = location.join("only-extract-never-run.exe");
    fs::copy(std::env::current_exe()?, &fixture_exe)?;
    let factory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let mut pictures = Vec::new();
    let mut cases = Vec::new();
    for (case, sizes, sparse) in [
        ("only-16", &[(16, 16)][..], false),
        ("only-32", &[(32, 32)][..], false),
        ("full-256", &[(256, 256)][..], false),
        (
            "multi",
            &[(16, 16), (32, 32), (48, 48), (256, 256)][..],
            false,
        ),
        ("sparse-256", &[(256, 256)][..], true),
        ("non-square", &[(32, 16)][..], false),
        (
            "multi-runas",
            &[(16, 16), (32, 32), (48, 48), (256, 256)][..],
            false,
        ),
    ] {
        let ico_path = location.join(format!("{case}.ico"));
        let link_path = location.join(format!("{case}.lnk"));
        ico(&ico_path, sizes, sparse, false)?;
        let flags = link(&link_path, &fixture_exe, &ico_path, case == "multi-runas")?;
        assert_eq!(flags & SLDF_RUNAS_USER.0 as u32 != 0, case == "multi-runas");
        let (native, list_tiles) = native_icons(&link_path, &factory)?;
        let direct = icon(&ico_path, EDGE, &factory)?;
        let drawn = icon(&link_path, EDGE, &factory)?;
        let direct_art = art(&direct);
        let drawn_art = art(&drawn);
        let span = |art: &Value, axis: usize| {
            let bounds = art["art_bounds"]
                .as_array()
                .expect("fixture color available");
            bounds[axis + 2].as_i64().unwrap() - bounds[axis].as_i64().unwrap()
        };
        // The native shortcut canvas itself may be 256 px; only the
        // measured colored artwork distinguishes the padded low-res case.
        if matches!(case, "only-16" | "only-32" | "full-256" | "multi") {
            assert!(
                span(&drawn_art, 0) > 40,
                "{case}: shortcut artwork stayed shrunken: {drawn_art}"
            );
        }
        if case == "sparse-256" {
            assert!(
                (16..=22).contains(&span(&drawn_art, 0)),
                "intentionally sparse art was enlarged: {drawn_art}"
            );
        }
        if case == "non-square" {
            let (w, h) = (span(&direct_art, 0), span(&direct_art, 1));
            assert!(
                (w - 2 * h).abs() <= 3,
                "width/height ratio changed: {direct_art}"
            );
        }
        cases.push(json!({"case":case,"dimensions":sizes,"link_flags":flags,"native":native,"direct_74":direct_art,"rendered_74":drawn_art}));
        let mut tiles = vec![direct, drawn];
        tiles.extend(list_tiles);
        pictures.push(tiles);
    }
    let normal = &pictures[3][1];
    let elevated = &pictures[6][1];
    let different = normal
        .bytes
        .chunks_exact(4)
        .zip(elevated.bytes.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    bmp(
        &location.join("columns-direct-preview-small-large-extralarge-jumbo.bmp"),
        &pictures,
    )?;
    let badges = badge_matrix(&location, &factory)?;
    fs::write(
        location.join("icon-observations.json"),
        serde_json::to_vec_pretty(&json!({
            "scope":"Generated ICO and .lnk extraction only; no interactive view, desktop input or execution",
            "target_physical_px":EDGE,"cases":cases,"runas_vs_normal_changed_pixels":different,
            "badge_matrix":badges
        }))?,
    )?;
    println!("{}", location.display());
    Ok(())
}
