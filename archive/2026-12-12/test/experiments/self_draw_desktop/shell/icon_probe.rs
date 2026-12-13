//! Extracts disposable icon fixtures and three built-in Shell identities.
//! No activation, interactive window, desktop write, elevation, or cache reset.
use super::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

const EDGE: i32 = 74;
const BG: [u8; 3] = [64, 48, 32];
const INK: [u8; 4] = [24, 40, 231, 255];

#[test]
#[ignore = "read-only verification of the installed Windows Recycle Bin icon pair"]
fn native_recycle_bin_empty_and_full_icons() -> Result<()> {
    unsafe {
        OleInitialize(None)?;
    }
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _ole = Ole;
    let wic = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let size = SIZE { cx: EDGE, cy: EDGE };
    let empty = recycle_bin::configured_icon(false, size, &wic).ok_or("missing empty bin image")?;
    let full = recycle_bin::configured_icon(true, size, &wic).ok_or("missing full bin image")?;
    assert!(empty.alpha_bounds().is_some() && full.alpha_bounds().is_some());
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        SHQueryRecycleBinW(PCWSTR::null(), &mut info)?;
    }
    let path = Path::new(recycle_bin::PATH);
    let live = namespace_icon(path, &item(path)?, EDGE, &wic)?;
    assert_eq!(
        live.bytes,
        if info.i64NumItems > 0 { &full } else { &empty }.bytes
    );
    // Users may deliberately assign the same artwork to both states.
    let output = report_root()?.join("empty-full-current.bmp");
    println!(
        "system bin pair differs={}, current_full={}, {}",
        empty.bytes != full.bytes,
        info.i64NumItems > 0,
        output.display()
    );
    bmp(&output, &[vec![empty, full, live]])
}

fn report_root() -> Result<PathBuf> {
    let root = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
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
    colored_ico(path, shapes, sparse, baked, INK)
}

fn colored_ico(
    path: &Path,
    shapes: &[(u16, u16)],
    sparse: bool,
    baked: bool,
    ink: [u8; 4],
) -> Result<()> {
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
                    ink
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
    let url = root.join("internet-shortcut.url");
    fs::write(
        &url,
        "[InternetShortcut]\r\nURL=https://example.invalid/\r\n",
    )?;
    let name = wide(&url);
    let native = ShellIcon::query(PCWSTR(name.as_ptr()), INDEXED_ICON).ok_or("URL icon missing")?;
    let arrow_slot = unsafe { SHGetIconOverlayIndexW(PCWSTR::null(), IDO_SHGIOI_LINK as i32) };
    let hidden = icon_with_appearance(
        &url,
        EDGE,
        factory,
        Appearances {
            arrow: Hide,
            shield: Hide,
        },
    )?;
    let native_arrow = (1..=15).contains(&arrow_slot) && native.overlay == arrow_slot as u32;
    let may_stamp = native_arrow || native.overlay == 0;
    if native_arrow {
        let expected_body = image_list_body(
            &image_lists(EDGE),
            native.index,
            0,
            SIZE { cx: EDGE, cy: EDGE },
            factory,
        )?;
        assert_eq!(
            hidden.bytes, expected_body.bytes,
            "hide must remove the native arrow"
        );
    }
    let mut internet = Vec::new();
    for arrow in [System, Hide, Show] {
        let drawn = icon_with_appearance(
            &url,
            EDGE,
            factory,
            Appearances {
                arrow,
                shield: Show,
            },
        )?;
        let diff = differences(&hidden, &drawn);
        let expected = may_stamp && (arrow == Show || arrow == System && native_arrow);
        assert_eq!(
            [diff[0], diff[1], diff[3]],
            [0; 3],
            "URL body or shield changed"
        );
        assert_eq!(diff[2] > 0, expected, "URL {arrow:?}: {diff:?}");
        result.push(
            json!({"case":"internet-shortcut.url","arrow":format!("{arrow:?}").to_lowercase(),
            "shield":"show","native_overlay":native.overlay,"arrow_slot":arrow_slot,
            "changed_pixels_tl_tr_bl_br":diff}),
        );
        internet.push(drawn);
    }
    bmp(
        &root.join("internet-shortcut-system-hide-show.bmp"),
        &[internet],
    )?;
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

fn namespace_sources(root: &Path, wic: &IWICImagingFactory) -> Result<Value> {
    let desired = SIZE { cx: EDGE, cy: EDGE };
    let mut rows = Vec::new();
    let mut metrics = Vec::new();
    for (title, parsing_name) in [
        ("this-pc", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"),
        ("recycle-bin", "::{645FF040-5081-101B-9F08-00AA002F954E}"),
        ("network", "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}"),
    ] {
        let item = item(Path::new(parsing_name))?;
        let pidl = Pidl(unsafe { SHGetIDListFromObject(&item)? });
        let name = PCWSTR(pidl.0.cast());
        let legacy = ShellIcon::query(name, SHGFI_PIDL | SHGFI_ICON | SHGFI_ADDOVERLAYS)
            .ok_or("system namespace returned no default icon")?;
        let raw = unsafe { wic.CreateBitmapFromHICON(legacy.icon.0)? };
        let (mut old_width, mut old_height) = (0, 0);
        unsafe { raw.GetSize(&mut old_width, &mut old_height)? };
        let old = legacy.raster(desired, wic)?;
        let native = ShellIcon::query(name, SHGFI_PIDL | INDEXED_ICON)
            .ok_or("system namespace returned no indexed icon")?;
        let sources = image_lists(EDGE);
        let (edge, list) = sources.first().ok_or("Shell image lists missing")?;
        let exact = list_image(list, native.index, native.overlay, wic, Some(desired))?;
        let fixed = namespace_icon(Path::new(parsing_name), &item, EDGE, wic)?;
        assert!(
            *edge >= EDGE,
            "{title}: Shell has no sufficiently large source"
        );
        assert_eq!(
            fixed.bytes, exact.bytes,
            "{title}: did not use the higher-resolution source"
        );
        let diff = differences(&old, &fixed);
        if old_width < EDGE as u32 {
            assert_ne!(
                diff, [0; 4],
                "{title}: only the old upscaled pixels survived"
            );
        }
        rows.push(vec![old, fixed]);
        metrics.push(
            json!({"case":title,"prior_source":[old_width,old_height],"chosen_source_edge":edge,
            "changed_pixels_tl_tr_bl_br":diff}),
        );
    }
    bmp(&root.join("namespace-old-new.bmp"), &rows)?;
    Ok(json!(metrics))
}

fn live_link_reads(root: &Path, program: &Path, wic: &IWICImagingFactory) -> Result<Value> {
    use crate::{
        desktop::{Area, NativeEntry},
        host::Ids,
        input::Point,
        live::LiveItems,
    };
    use windows::Win32::Foundation::RECT;
    let path = root.join("same-name-runas.lnk");
    let first = root.join("same-16px-asset.ico");
    let replacement = root.join("replacement-16px-asset.ico");
    let second = root.join("baked-corner.ico");
    let new_ink = [225, 92, 25, 255];
    let desired = SIZE { cx: EDGE, cy: EDGE };
    let source = |path: &Path| icon_resource::ico(path, desired, wic, IconScale::Standard);
    ico(&first, &[(16, 16)], false, false)?;
    colored_ico(&replacement, &[(16, 16)], false, false, new_ink)?;
    link(&path, program, &first, true)?;
    let inventory = [NativeEntry {
        path: path.clone(),
        name: "same-name-runas".into(),
        item: item(&path)?,
        desktop_pidl: std::rc::Rc::new(crate::desktop::Pidl(std::ptr::null_mut())),
        position: Point { x: 80, y: 80 },
        folder: false,
        filesystem: true,
        renamed: None,
    }];
    let area = RECT {
        left: 0,
        top: 0,
        right: 800,
        bottom: 600,
    };
    let source_view = LiveItems::new(
        &inventory,
        Area {
            monitor: area,
            work: area,
        },
        wic,
    );
    let mut ids = Ids::default();
    let initial = source_view.entries(EDGE, &mut ids)?.remove(0);
    let targeted = source_view.item_icon(&path, EDGE)?;
    assert_eq!(
        initial.icon.bytes, targeted.bytes,
        "unchanged targeted refresh must not flash"
    );
    let bounds = art(&initial.icon);
    let art_bounds = bounds["art_bounds"]
        .as_array()
        .expect("visible colored source");
    let span = |i: usize| art_bounds[i + 2].as_u64().unwrap() - art_bounds[i].as_u64().unwrap();
    assert_eq!(
        [span(0), span(1)],
        [56, 56],
        "16px source must fill its expected area"
    );
    let center = |raster: &Raster| -> [u8; 4] {
        let offset = ((EDGE / 2) * (EDGE + 1) * 4) as usize;
        raster.bytes[offset..offset + 4].try_into().unwrap()
    };
    assert_eq!(center(&initial.icon), INK);
    // Edit only the referenced ICO; the link path and IconLocation are unchanged.
    fs::copy(&replacement, &first)?;
    let targeted = source_view.item_icon(&path, EDGE)?;
    assert_eq!(
        center(&targeted),
        new_ink,
        "targeted read must bypass the stale Shell raster"
    );
    let reload = source_view.entries(EDGE, &mut ids)?.remove(0);
    assert_eq!(reload.id, initial.id);
    assert_eq!(
        reload.icon.bytes, targeted.bytes,
        "full reload must not restore stale artwork"
    );
    let hide = Appearances {
        arrow: BadgeMode::Hide,
        shield: BadgeMode::Hide,
    };
    let before = icon_with_appearance(&path, EDGE, wic, hide)?;
    assert_eq!(center(&before), new_ink);
    let bounds = before
        .alpha_bounds()
        .expect("16px icon should remain visible");
    assert_eq!(
        [bounds.left, bounds.top, bounds.right, bounds.bottom],
        [9, 9, 65, 65],
        "the low-resolution body's visible bounds and center must be preserved"
    );
    link(&path, program, &second, true)?;
    let after = icon_with_appearance(&path, EDGE, wic, hide)?;
    assert_eq!(
        after.bytes,
        source(&second)?.bytes,
        "fresh artwork and baked corner survive"
    );
    assert_ne!(before.bytes, after.bytes);
    let shown = icon_with_appearance(
        &path,
        EDGE,
        wic,
        Appearances {
            arrow: BadgeMode::Show,
            shield: BadgeMode::Show,
        },
    )?;
    let diff = differences(&after, &shown);
    assert_eq!(diff[..2], [0, 0]);
    assert!(
        diff[2] > 0 && diff[3] > 0,
        "both separable marks stay independent: {diff:?}"
    );

    let default = root.join("default-artwork.lnk");
    unsafe {
        let value: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let target = wide(program);
        value.SetPath(PCWSTR(target.as_ptr()))?;
        let name = wide(&default);
        value
            .cast::<IPersistFile>()?
            .Save(PCWSTR(name.as_ptr()), true)?;
    }
    assert!(explicit_shortcut_body(&default, desired, wic).is_none());
    assert!(
        icon(&default, EDGE, wic)?.alpha_bounds().is_some(),
        "default Shell glyph must survive"
    );
    bmp(
        &root.join("same-shortcut-initial-targeted-reload.bmp"),
        &[
            vec![initial.icon, targeted, reload.icon],
            vec![before, after, shown],
        ],
    )?;
    Ok(
        json!({"same_link_path":true,"first_source":16,"first_source_art_wh":[span(0),span(1)],"second_source":256,
        "initial_targeted_changed_pixels":0,"ico_only_edit_center_before":INK,"ico_only_edit_center_after":new_ink,
        "targeted_reload_changed_pixels":0,
        "separable_badges_changed_pixels_tl_tr_bl_br":diff,"default_unchanged":true}),
    )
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
#[ignore = "standalone extraction report for disposable fixtures and built-in Shell icons"]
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
    let namespace = namespace_sources(&location, &factory)?;
    let refreshed = live_link_reads(&location, &fixture_exe, &factory)?;
    fs::write(
        location.join("icon-observations.json"),
        serde_json::to_vec_pretty(&json!({
            "scope":"Generated ICO/.lnk/.url and built-in Shell identities; no interactive view, desktop input or execution",
            "system_dpi":unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() },
            "target_physical_px":EDGE,"cases":cases,"runas_vs_normal_changed_pixels":different,
            "badge_matrix":badges,"namespace_sources":namespace,"refreshed_same_link":refreshed
        }))?,
    )?;
    println!("{}", location.display());
    Ok(())
}

#[test]
fn shortcut_modes_do_not_replace_an_unknown_overlay() {
    use BadgeMode::*;
    for mode in [System, Hide, Show] {
        assert_eq!(shortcut_overlay(7, 2, mode), (7, false));
        assert_eq!(shortcut_overlay(18, 2, mode), (18, false));
        assert_eq!(shortcut_overlay(2, -1, mode), (2, false));
    }
    assert_eq!(shortcut_overlay(2, 2, Hide), (0, false));
    assert_eq!(shortcut_overlay(2, 2, System), (0, true));
    assert_eq!(shortcut_overlay(0, 2, System), (0, false));
    assert_eq!(shortcut_overlay(0, 2, Show), (0, true));
}
