//! Same external probe injected into both clean revisions; no HWND, no input
//! and no system setting writes. The production Model renders to its own DIB.
use super::*;
use crate::{
    desktop::Raster,
    shell::{Appearances, BadgeMode, MenuAccess, PropertiesCommand},
};
use serde_json::{Value, json};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::Imaging::*,
        System::Com::*,
        UI::Shell::{IContextMenu, IShellLinkDataList, IShellLinkW, SLDF_RUNAS_USER, ShellLink},
    },
    core::{Interface, PCWSTR},
};
use windows_sys::Win32::System::LibraryLoader::{
    BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW,
};

const DPIS: [u32; 6] = [96, 120, 144, 168, 192, 288];
const VIEW: RECT = RECT {
    left: 0,
    top: 0,
    right: 1200,
    bottom: 880,
};
const SQUARE: [(u16, u16); 9] = [
    (16, 16),
    (32, 32),
    (48, 48),
    (60, 60),
    (72, 72),
    (84, 84),
    (96, 96),
    (128, 128),
    (256, 256),
];
const RECTANGULAR: [(u16, u16); 3] = [(32, 16), (128, 64), (256, 128)];
const PADDED: [(u16, u16); 3] = [(48, 48), (128, 128), (256, 256)];

#[derive(Clone, Copy)]
enum Shape {
    Full,
    Sparse,
    Padded,
}
#[derive(Clone)]
struct Frame {
    w: u16,
    h: u16,
    mark: [u8; 4],
    dib: Vec<u8>,
}

fn marker(edge: u16, family: u8) -> [u8; 4] {
    [(edge / 2) as u8, 36 + family * 28, 196 - family * 14, 255]
}
fn frame(w: u16, h: u16, family: u8, shape: Shape) -> Frame {
    let (wide, high) = (usize::from(w), usize::from(h));
    let (art_w, art_h) = if matches!(shape, Shape::Padded) && w == 256 {
        (48, 48)
    } else {
        (wide, high)
    };
    let mark = marker(art_w as u16, family);
    let (lower, upper) = if matches!(shape, Shape::Sparse) {
        (3, 5)
    } else {
        (1, 7)
    };
    let pitch = wide.div_ceil(32) * 4;
    let mut dib = Vec::new();
    dib.extend(40u32.to_le_bytes());
    dib.extend(u32::from(w).to_le_bytes());
    dib.extend((2 * u32::from(h)).to_le_bytes());
    dib.extend([1, 0, 32, 0]);
    dib.extend([0; 24]);
    let mut mask = vec![0u8; pitch * high];
    for y in 0..high {
        for x in 0..wide {
            if !(art_w * lower / 8..art_w * upper / 8).contains(&x)
                || !(art_h * lower / 8..art_h * upper / 8).contains(&y)
            {
                dib.extend([0; 4]);
                mask[y * pitch + x / 8] |= 1 << (7 - x % 8);
            } else if (art_h * 5 / 8..art_h * 7 / 8).contains(&y) && !matches!(shape, Shape::Sparse)
            {
                // The same body and position on every frame. Fine dark/bright
                // teeth deliberately absent from the low-resolution artwork.
                let stripes = if art_w < 128 { 4 } else { 12 };
                let v = if x * stripes / art_w % 2 == 0 {
                    21
                } else {
                    231
                };
                dib.extend([v, v, v, 255]);
            } else {
                dib.extend(mark);
            }
        }
    }
    dib.extend(mask);
    Frame { w, h, mark, dib }
}
fn frames(sizes: &[(u16, u16)], family: u8, shape: Shape) -> Vec<Frame> {
    sizes
        .iter()
        .map(|&(w, h)| frame(w, h, family, shape))
        .collect()
}
fn header(image: &Frame, container: &mut Vec<u8>) {
    container.extend([image.w as u8, image.h as u8, 0, 0, 1, 0, 32, 0]);
    container.extend((image.dib.len() as u32).to_le_bytes());
}
fn ico(path: &Path, frames: &[Frame]) -> Result<()> {
    let mut out = vec![0, 0, 1, 0];
    out.extend((frames.len() as u16).to_le_bytes());
    let mut offset = (6 + 16 * frames.len()) as u32;
    for image in frames {
        header(image, &mut out);
        out.extend(offset.to_le_bytes());
        offset += image.dib.len() as u32;
    }
    for image in frames {
        out.extend(&image.dib);
    }
    fs::write(path, out)?;
    Ok(())
}
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}
fn pe(path: &Path, groups: &[(u16, &[Frame])]) -> Result<()> {
    // Make a distinct PE from the test executable, then replace only its
    // resources through the native resource writer. Never execute the copy.
    fs::copy(std::env::current_exe()?, path)?;
    let path = wide(path);
    let update = unsafe { BeginUpdateResourceW(path.as_ptr(), 1) };
    if update.is_null() {
        return Err(windows::core::Error::from_thread().into());
    }
    let result = (|| -> Result<()> {
        let mut id = 100u16;
        let append = |kind: u16, id: u16, blob: &[u8]| -> Result<()> {
            if unsafe {
                UpdateResourceW(
                    update,
                    kind as usize as *const u16,
                    id as usize as *const u16,
                    0,
                    blob.as_ptr().cast(),
                    u32::try_from(blob.len())?,
                )
            } == 0
            {
                return Err(windows::core::Error::from_thread().into());
            }
            Ok(())
        };
        for &(group, resources) in groups {
            let mut directory = vec![0, 0, 1, 0];
            directory.extend((resources.len() as u16).to_le_bytes());
            for resource in resources {
                header(resource, &mut directory);
                directory.extend(id.to_le_bytes());
                append(3, id, &resource.dib)?;
                id += 1;
            }
            append(14, group, &directory)?;
        }
        Ok(())
    })();
    let saved = unsafe { EndUpdateResourceW(update, i32::from(result.is_err())) };
    result?;
    if saved == 0 {
        return Err(windows::core::Error::from_thread().into());
    }
    Ok(())
}
fn link(path: &Path, target: &Path, resource: &Path, index: i32, run_as: bool) -> Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(wide(target).as_ptr()))?;
        link.SetIconLocation(PCWSTR(wide(resource).as_ptr()), index)?;
        if run_as {
            let data: IShellLinkDataList = link.cast()?;
            data.SetFlags(data.GetFlags()? | SLDF_RUNAS_USER.0 as u32)?;
        }
        link.cast::<IPersistFile>()?
            .Save(PCWSTR(wide(path).as_ptr()), true)?;
    }
    Ok(())
}
struct Spec {
    key: &'static str,
    path: PathBuf,
    frames: Vec<Frame>,
}
fn specs(out: &Path) -> Result<Vec<Spec>> {
    let art = out.join("sources");
    fs::create_dir(&art)?;
    let source = |name: &str| art.join(name);
    let a = frames(&SQUARE, 0, Shape::Full);
    let b = frames(&SQUARE, 1, Shape::Full);
    let c = frames(&SQUARE, 2, Shape::Full);
    let padded = frames(&PADDED, 3, Shape::Padded);
    let only = frames(&[(16, 16)], 4, Shape::Full);
    let non_square = frames(&RECTANGULAR, 5, Shape::Full);
    let sparse = frames(&[(48, 48), (128, 128), (256, 256)], 6, Shape::Sparse);
    let target = source("not-an-application.txt");
    fs::write(&target, "Synthetic link target; never opened.")?;
    ico(&source("multi.ico"), &a)?;
    ico(&source("16.ico"), &only)?;
    ico(&source("wide.ico"), &non_square)?;
    ico(&source("sparse.ico"), &sparse)?;
    pe(&source("artwork.exe"), &[(7, &b), (301, &c)])?;
    pe(&source("padded.exe"), &[(7, &padded)])?;
    for (name, art, index, run_as) in [
        ("multi-ico.lnk", "multi.ico", 0, false),
        ("by-ordinal.lnk", "artwork.exe", 0, false),
        ("by-id.lnk", "artwork.exe", -301, false),
        ("padded.lnk", "padded.exe", 0, false),
        ("bounded.lnk", "16.ico", 0, false),
        ("run-as.lnk", "artwork.exe", 0, true),
    ] {
        link(&source(name), &target, &source(art), index, run_as)?;
    }
    Ok([
        ("multi_ico", "multi.ico", &a),
        ("multi_link_ico", "multi-ico.lnk", &a),
        ("multi_pe_ordinal", "by-ordinal.lnk", &b),
        ("multi_pe_resource_id", "by-id.lnk", &c),
        ("padded_pe", "padded.lnk", &padded),
        ("bounded_16_link", "bounded.lnk", &only),
        ("non_square_ico", "wide.ico", &non_square),
        ("intentional_sparse_ico", "sparse.ico", &sparse),
        ("runas_pe", "run-as.lnk", &b),
    ]
    .into_iter()
    .map(|(key, path, frames)| Spec {
        key,
        path: source(path),
        frames: frames.clone(),
    })
    .collect())
}

struct SampleHost<'a> {
    specs: &'a [Spec],
    wic: &'a IWICImagingFactory,
    canvas_override: Option<i32>,
}
impl Host for SampleHost<'_> {
    fn is_live(&self) -> bool {
        true
    }
    fn profile(&self, area: Area, dpi: u32) -> Result<Profile> {
        let mut p = Profile::standalone(area, dpi);
        if let Some(logical) = self.canvas_override {
            // Reuse the production DIP rounding. The independently observed
            // real target 74px @ 144 DPI corresponds to 49 logical px.
            p.icon = p.px(logical);
            p.inset.x = (p.grid.step.x - p.icon) / 2;
        }
        Ok(p)
    }
    fn background(&self, _: Area) -> Result<Background> {
        Ok(Background::transparent())
    }
    fn item_paths(&self) -> Result<Vec<PathBuf>> {
        Ok(self.specs.iter().map(|s| s.path.clone()).collect())
    }
    fn entries(&self, icons: i32, ids: &mut Ids) -> Result<Vec<Entry>> {
        self.specs
            .iter()
            .map(|s| {
                Ok(Entry {
                    id: ids.id(&s.path),
                    path: s.path.clone(),
                    name: format!("{} 图标", s.key),
                    folder: false,
                    icon: shell::icon(&s.path, icons, self.wic)?,
                    native_position: None,
                })
            })
            .collect()
    }
    fn folder_icon(&self, _: &Path, _: i32) -> Result<Raster> {
        unreachable!()
    }
    fn menu(&self, _: HWND, _: Option<&[PathBuf]>) -> Result<IContextMenu> {
        unreachable!()
    }
    fn menu_access(&self, _: Option<&[PathBuf]>) -> MenuAccess {
        unreachable!()
    }
    fn properties(
        &self,
        _: HWND,
        _: &[PathBuf],
        _: &IContextMenu,
        _: PropertiesCommand,
        _: POINT,
    ) -> Result<()> {
        unreachable!()
    }
    fn open(&self, _: HWND, _: &[PathBuf]) -> Result<()> {
        unreachable!()
    }
    fn drag(&self, _: HWND, _: &[PathBuf], _: &Path) -> Result<FolderDrag> {
        unreachable!()
    }
}

fn bounds(r: &Raster) -> Option<[i32; 4]> {
    r.alpha_bounds().map(|p| [p.left, p.top, p.right, p.bottom])
}
fn pixels(a: &Raster, b: &Raster) -> [u32; 4] {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let mut q = [0; 4];
    for (n, (p, s)) in a
        .bytes
        .chunks_exact(4)
        .zip(b.bytes.chunks_exact(4))
        .enumerate()
    {
        if p != s {
            let (x, y) = (n as u32 % a.width, n as u32 / a.width);
            q[usize::from(x >= a.width / 2) + 2 * usize::from(y >= a.height / 2)] += 1;
        }
    }
    q
}
fn diff_box(a: &Raster, b: &Raster) -> Option<[u32; 4]> {
    let mut bounds = [a.width, a.height, 0, 0];
    for (index, (p, q)) in a
        .bytes
        .chunks_exact(4)
        .zip(b.bytes.chunks_exact(4))
        .enumerate()
    {
        if p == q {
            continue;
        }
        let (x, y) = (index as u32 % a.width, index as u32 / a.width);
        bounds = [
            bounds[0].min(x),
            bounds[1].min(y),
            bounds[2].max(x + 1),
            bounds[3].max(y + 1),
        ];
    }
    (bounds[0] < bounds[2]).then_some(bounds)
}
fn probe_role(
    s: &Spec,
    edge: i32,
    wic: &IWICImagingFactory,
    out: &Path,
    dpi: u32,
) -> Result<Value> {
    let draw =
        |arrow, shield| shell::dpi_review_icon(&s.path, edge, wic, Appearances { arrow, shield });
    let hidden = draw(BadgeMode::Hide, BadgeMode::Hide)?;
    let arrow = draw(BadgeMode::Show, BadgeMode::Hide)?;
    let shield = draw(BadgeMode::Hide, BadgeMode::Show)?;
    let x = hidden.width / 2;
    let y = hidden.height / 2;
    let i = ((y * hidden.width + x) * 4) as usize;
    let center = &hidden.bytes[i..i + 4];
    let tagged = s
        .frames
        .iter()
        .filter(|frame| {
            frame
                .mark
                .iter()
                .zip(center)
                .all(|(&expect, &actual)| expect.abs_diff(actual) <= 3)
        })
        .map(|frame| [frame.w, frame.h])
        .collect::<Vec<_>>();
    let art_count = hidden.bytes.chunks_exact(4).filter(|p| p[3] > 127).count();
    fs::write(out.join(format!("{dpi}-{}.bgra", s.key)), &hidden.bytes)?;
    Ok(
        json!({"case":s.key,"physical":[hidden.width,hidden.height],"body_bounds":bounds(&hidden),
        "visible_pixels_alpha_gt_127":art_count,"observed_center_bgra":center,
        "matching_original_frame_marker":tagged,
        "source_frame_inventory":s.frames.iter().map(|p|json!({"dimensions":[p.w,p.h],"marker":p.mark})).collect::<Vec<_>>(),
        "arrow_diff_tl_tr_bl_br":pixels(&hidden,&arrow),
        "shield_diff_tl_tr_bl_br":pixels(&hidden,&shield),
        "arrow_changed_bounds":diff_box(&hidden,&arrow),"shield_changed_bounds":diff_box(&hidden,&shield)}),
    )
}

fn scene(
    out: &Path,
    specs: &[Spec],
    wic: &IWICImagingFactory,
    dpi: u32,
    logical: Option<i32>,
    tag: &str,
) -> Result<Value> {
    let host = SampleHost {
        specs,
        wic,
        canvas_override: logical,
    };
    let mut model = Model::new(
        &host,
        Area {
            monitor: VIEW,
            work: VIEW,
        },
        dpi,
    )?;
    let edge = model.profile.icon;
    let mut bodies = Vec::new();
    for row in specs {
        bodies.push(probe_role(row, edge, wic, out, dpi)?);
    }
    model.paint(HWND::default())?;
    let backing = model.render.dpi_review_pixels()?;
    assert_eq!(backing.len(), (VIEW.right * VIEW.bottom * 4) as usize);
    fs::write(out.join(format!("{dpi}-{tag}-surface.bgra")), backing)?;
    let state = model.inspect();
    let items = state["items"].as_array().unwrap();
    assert_eq!(items.len(), specs.len());
    for item in items {
        let icon = item["icon"].as_array().unwrap();
        assert_eq!(
            icon[2].as_i64().unwrap() - icon[0].as_i64().unwrap(),
            i64::from(edge)
        );
        assert_eq!(
            icon[3].as_i64().unwrap() - icon[1].as_i64().unwrap(),
            i64::from(edge)
        );
    }
    Ok(
        json!({"dpi":dpi,"scale_percent":dpi*100/96,"physical_canvas":edge,
        "grid_step":[model.profile.grid.step.x,model.profile.grid.step.y],
        "surface_pixels":[VIEW.right,VIEW.bottom],
        "roles":bodies,"geometry":items}),
    )
}

// GAME is the only real file this probe is ever allowed to look up. The
// Known Folder API supplies only the two roots; neither is enumerated.
fn checked_local(path: &Path, require_file: bool) -> bool {
    use std::{
        os::windows::fs::MetadataExt,
        path::{Component, Prefix},
    };
    use windows_sys::Win32::{
        Storage::FileSystem::GetDriveTypeW,
        System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
    };
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let drive = [u16::from(letter), 58, 92, 0];
    let chain: Vec<_> = path.ancestors().collect();
    path.is_absolute()
        && !path.components().any(|p| matches!(p, Component::ParentDir))
        && matches!(
            unsafe { GetDriveTypeW(drive.as_ptr()) },
            DRIVE_FIXED | DRIVE_RAMDISK | DRIVE_REMOVABLE
        )
        && chain
            .into_iter()
            .rev()
            .filter(|p| p.is_absolute())
            .all(|p| {
                std::fs::symlink_metadata(p).is_ok_and(|meta| {
                    meta.file_attributes() & (0x1400 | 0x40000 | 0x400000) == 0
                        && (p != path || meta.is_file() || !require_file && meta.is_dir())
                })
            })
}
fn saved_path(raw: &[u16]) -> Result<PathBuf> {
    let end = raw
        .iter()
        .position(|&v| v == 0)
        .ok_or("unterminated Shell location")?;
    if end == 0 || end + 1 == raw.len() {
        return Err("missing complete Shell location".into());
    }
    if raw[..end].contains(&37) {
        let mut expanded = [0u16; 2048];
        let count = unsafe {
            windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW(
                raw.as_ptr(),
                expanded.as_mut_ptr(),
                expanded.len() as u32,
            )
        } as usize;
        if count <= 1 || count >= expanded.len() || expanded[..count - 1].contains(&37) {
            return Err("safe expansion of local Shell location unavailable".into());
        }
        return Ok(PathBuf::from(std::ffi::OsString::from_wide(
            &expanded[..count - 1],
        )));
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&raw[..end])))
}

struct Game {
    spec: Spec,
    reference_ico: PathBuf,
    frame_wh: [u16; 2],
    explicit_group_index: i32,
}
fn game_source(out: &Path) -> Result<Game> {
    use windows::Win32::UI::Shell::{
        Common::ITEMIDLIST, FOLDERID_Desktop, FOLDERID_PublicDesktop, GIL_FORSHELL,
        GIL_NOTFILENAME, IExtractIconW, IShellFolder, KF_FLAG_DONT_VERIFY, SHBindToParent,
        SHGetKnownFolderPath, SHParseDisplayName, SLDF_HAS_DARWINID, SLGP_RAWPATH,
    };
    let paths = [FOLDERID_Desktop, FOLDERID_PublicDesktop]
        .into_iter()
        .filter_map(|folder| {
            let handle =
                unsafe { SHGetKnownFolderPath(&folder, KF_FLAG_DONT_VERIFY, None) }.ok()?;
            let value = unsafe { handle.to_string() };
            unsafe {
                CoTaskMemFree(Some(handle.0.cast()));
            }
            Some(PathBuf::from(value.ok()?).join("GAME.lnk"))
        })
        .filter(|p| checked_local(p, true))
        .collect::<Vec<_>>();
    let [path] = paths.as_slice() else {
        return Err("unique safe GAME.lnk not found".into());
    };
    let (explicit_source, index) = unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?
            .Load(PCWSTR(wide(path).as_ptr()), STGM_READ)?;
        if link.cast::<IShellLinkDataList>()?.GetFlags()? & SLDF_HAS_DARWINID.0 as u32 != 0 {
            return Err("GAME now needs installer resolution".into());
        }
        let mut raw = [0u16; 1024];
        let mut index = 0;
        let mut target = [0u16; 1024];
        link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        let to = saved_path(&target)?;
        if !checked_local(&to, false)
            || to.extension().is_some_and(|x| {
                [
                    "lnk",
                    "url",
                    "appref-ms",
                    "website",
                    "library-ms",
                    "search-ms",
                    "scf",
                ]
                .iter()
                .any(|k| x.eq_ignore_ascii_case(k))
            })
        {
            return Err("GAME no longer has a local target".into());
        }
        link.GetIconLocation(&mut raw, &mut index)?;
        (saved_path(&raw)?, index)
    };
    if !checked_local(&explicit_source, true)
        || !explicit_source.extension().is_some_and(|x| {
            ["exe", "dll", "icl", "cpl", "mun"]
                .iter()
                .any(|k| x.eq_ignore_ascii_case(k))
        })
    {
        return Err("GAME no longer has the audited, safe explicit local PE source".into());
    }
    // Ask the real handler whether it recognizes exactly the link's filename
    // and group index before touching resource bytes; do not resolve its target.
    let (handler_source, handler_idx) = unsafe {
        struct Pidl(*mut ITEMIDLIST);
        impl Drop for Pidl {
            fn drop(&mut self) {
                unsafe { CoTaskMemFree(Some(self.0.cast())) }
            }
        }
        let mut full = Pidl(std::ptr::null_mut());
        let mut child = std::ptr::null_mut();
        SHParseDisplayName(PCWSTR(wide(path).as_ptr()), None, &mut full.0, 0, None)?;
        let owner: IShellFolder = SHBindToParent(full.0, Some(&mut child))?;
        let handler: IExtractIconW = owner.GetUIObjectOf(HWND::default(), &[child], None)?;
        let (mut location, mut i, mut flags) = ([0u16; 1024], 0, 0);
        handler.GetIconLocation(GIL_FORSHELL, &mut location, &mut i, &mut flags)?;
        if flags & GIL_NOTFILENAME != 0 {
            return Err("GAME handler does not name a file".into());
        }
        (saved_path(&location)?, i)
    };
    if !checked_local(&handler_source, true)
        || std::fs::canonicalize(&handler_source)? != std::fs::canonicalize(&explicit_source)?
        || handler_idx != index
    {
        return Err("GAME link and Shell handler disagree on its source".into());
    }
    let images = read_group(&explicit_source, index)?;
    let frame = images
        .iter()
        .max_by_key(|p| u32::from(p.w) * u32::from(p.h))
        .ok_or("empty GAME icon group")?;
    let reference_ico = out.join("sources/game-reference-raw.ico");
    ico(&reference_ico, std::slice::from_ref(frame))?;
    Ok(Game {
        spec: Spec {
            key: "GAME",
            path: path.clone(),
            frames: Vec::new(),
        },
        reference_ico,
        frame_wh: [frame.w, frame.h],
        explicit_group_index: index,
    })
}

fn read_group(path: &Path, index: i32) -> Result<Vec<Frame>> {
    use windows_sys::Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::{
            EnumResourceNamesW, FindResourceW, LOAD_LIBRARY_AS_DATAFILE,
            LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW, LoadResource, LockResource,
            SizeofResource,
        },
    };
    struct Mapping(HMODULE);
    impl Drop for Mapping {
        fn drop(&mut self) {
            unsafe {
                FreeLibrary(self.0);
            }
        }
    }
    let file = wide(path);
    let module = Mapping(unsafe {
        LoadLibraryExW(
            file.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        )
    });
    if module.0.is_null() {
        return Err("could not map the explicit icon as data".into());
    }
    unsafe extern "system" fn collect(
        _: HMODULE,
        _: *const u16,
        name: *const u16,
        param: isize,
    ) -> i32 {
        let out = unsafe { &mut *(param as *mut Vec<Vec<u16>>) };
        if name as usize <= u16::MAX as usize {
            out.push(vec![name as usize as u16]);
        } else {
            let (mut string, mut i) = (Vec::new(), 0);
            while i < 1024 {
                let value = unsafe { *name.add(i) };
                string.push(value);
                if value == 0 {
                    break;
                }
                i += 1;
            }
            if string.last() == Some(&0) {
                out.push(string);
            }
        }
        1
    }
    let group_kind = 14 as *const u16;
    let mut group_names = Vec::<Vec<u16>>::new();
    let group_name = if index < 0 {
        usize::from(u16::try_from(index.unsigned_abs())?) as *const u16
    } else {
        unsafe {
            EnumResourceNamesW(
                module.0,
                group_kind,
                Some(collect),
                &mut group_names as *mut _ as isize,
            );
        }
        let name = group_names
            .get(index as usize)
            .ok_or("explicit group index absent")?;
        if name.len() == 1 {
            usize::from(name[0]) as *const u16
        } else {
            name.as_ptr()
        }
    };
    let read = |kind: *const u16, name: *const u16| -> Result<Vec<u8>> {
        let offset = unsafe { FindResourceW(module.0, name, kind) };
        if offset.is_null() {
            return Err("PE group or image not found".into());
        }
        let size = unsafe { SizeofResource(module.0, offset) } as usize;
        let memory = unsafe { LockResource(LoadResource(module.0, offset)) };
        if memory.is_null() || size == 0 || size > 2 * 1024 * 1024 {
            return Err("unusable icon resource bytes".into());
        }
        Ok(unsafe { std::slice::from_raw_parts(memory.cast(), size) }.to_vec())
    };
    let directory = read(group_kind, group_name)?;
    if directory.get(..4) != Some(&[0, 0, 1, 0][..]) || directory.len() < 6 {
        return Err("bad icon group".into());
    }
    let count = u16::from_le_bytes(directory[4..6].try_into()?) as usize;
    let raw = directory
        .get(6..6 + 14 * count)
        .ok_or("truncated PE group")?;
    raw.chunks_exact(14)
        .map(|entry| {
            let dimension = |v| if v == 0 { 256 } else { u16::from(v) };
            let id = u16::from_le_bytes(entry[12..14].try_into()?);
            Ok(Frame {
                w: dimension(entry[0]),
                h: dimension(entry[1]),
                mark: [0; 4],
                dib: read(3 as *const u16, usize::from(id) as *const u16)?,
            })
        })
        .collect()
}

fn game_rows(out: &Path, wic: &IWICImagingFactory) -> Result<Value> {
    let game = game_source(out)?;
    let source = unsafe {
        let image = wic.CreateDecoderFromFilename(
            PCWSTR(wide(&game.reference_ico).as_ptr()),
            None,
            windows::Win32::Foundation::GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        image.GetFrame(0)?.cast::<IWICBitmapSource>()?
    };
    let rows = std::slice::from_ref(&game.spec);
    let mut result = Vec::new();
    for dpi in DPIS {
        let mut sample = scene(out, rows, wic, dpi, Some(49), "game")
            .map_err(|_| "production scene cannot render the approved GAME sample")?;
        let size = i32::try_from(sample["physical_canvas"].as_i64().unwrap())?;
        let reference = Raster::from_wic(
            wic,
            &source,
            Some(windows::Win32::Foundation::SIZE { cx: size, cy: size }),
        )?;
        let hidden = shell::dpi_review_icon(
            &game.spec.path,
            size,
            wic,
            Appearances {
                arrow: BadgeMode::Hide,
                shield: BadgeMode::Hide,
            },
        )
        .map_err(|_| "production decode failed for approved GAME item")?;
        assert_eq!(
            (hidden.width, hidden.height),
            (reference.width, reference.height)
        );
        let delta = pixels(&hidden, &reference);
        sample["pixel_equal_shell_list_canvases"] =
            json!(matching_shell_tiers(&game.spec.path, size, wic, &hidden)?);
        fs::write(
            out.join(format!("{dpi}-GAME-resource-reference.bgra")),
            &reference.bytes,
        )?;
        sample["explicit_group_frame"] = json!(game.frame_wh);
        sample["shell_index_matches_explicit_link"] = json!(true);
        sample["explicit_group_index"] = json!(game.explicit_group_index);
        sample["different_from_resource_reference_quadrants"] = json!(delta);
        result.push(sample);
    }
    Ok(json!(result))
}

fn matching_shell_tiers(
    path: &Path,
    size: i32,
    wic: &IWICImagingFactory,
    observed: &Raster,
) -> Result<Vec<[i32; 2]>> {
    use windows::Win32::{
        Foundation::SIZE,
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::*,
        },
    };
    let mut info = SHFILEINFOW::default();
    let name = wide(path);
    let result = unsafe {
        SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            Default::default(),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX,
        )
    };
    if result == 0 {
        return Err("GAME did not expose a read-only list index".into());
    }
    let mut matches = Vec::new();
    for kind in [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE, SHIL_JUMBO] {
        let Some(list) = unsafe { SHGetImageList::<IImageList>(kind as i32) }.ok() else {
            continue;
        };
        let (mut w, mut h) = (0, 0);
        if unsafe { list.GetIconSize(&mut w, &mut h) }.is_err() {
            continue;
        }
        if let Ok(icon) = unsafe { list.GetIcon(info.iIcon, ILD_TRANSPARENT.0) } {
            let converted = (|| -> Result<Raster> {
                let image = unsafe { wic.CreateBitmapFromHICON(icon)? };
                Raster::from_wic(wic, &image.cast()?, Some(SIZE { cx: size, cy: size }))
            })();
            unsafe {
                let _ = DestroyIcon(icon);
            };
            if converted.is_ok_and(|image| image.bytes == observed.bytes) {
                matches.push([w, h]);
            }
        }
    }
    Ok(matches)
}

fn run() -> Result<()> {
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
        OleInitialize(None)?;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { OleUninitialize() }
        }
    }
    let _apt = Apartment;
    let out =
        PathBuf::from(std::env::var_os("DESKTOP_DPI_ICON_REVIEW_OUT").ok_or("no probe output")?);
    let wic: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let rows = specs(&out)?;
    let mut output = Vec::new();
    for dpi in DPIS {
        output.push(scene(&out, &rows, &wic, dpi, None, "synthetic")?);
    }
    let game = if std::env::var_os("DESKTOP_DPI_ICON_REVIEW_GAME").is_some() {
        game_rows(&out, &wic)?
    } else {
        Value::Null
    };
    fs::write(
        out.join("result.json"),
        serde_json::to_vec_pretty(&json!({
            "scope":"injected DPI, actual Shell/WIC decode and Direct2D offscreen; no HWND or input",
            "build_origin":env!("DESKTOP_EXPERIMENT_ROOT"),
            "actual_system_dpi":unsafe{windows_sys::Win32::UI::HiDpi::GetDpiForSystem()},
            "runs":output,
            "game":game,
        }))?,
    )?;
    Ok(())
}

#[test]
#[ignore = "run from a private archive with Measure-DesktopDpiIcons.ps1"]
fn dpi_icon_resolution_review() {
    run().unwrap();
}
