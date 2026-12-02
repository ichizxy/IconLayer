//! Opt-in Release witnesses for uniquely named disposable LIVE assets.
//! Screens, user paths and unrelated window captions are never emitted.
use super::*;
use std::{fs, os::windows::process::CommandExt, path::PathBuf, process::Command};
use windows::{
    Win32::System::Threading::*,
    core::{BOOL, PWSTR},
};

const LAYER: &str = "DesktopOrganizer.SelfDrawDesktop.Layer.v1";
const A_RGB: [u32; 2] = [0xfe19a7, 0x08fa8d];
const B_RGB: [u32; 2] = [0x17e6fd, 0xfd9a18];

fn point(x: i32, y: i32) -> POINT {
    POINT { x, y }
}
fn inside(r: RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}
fn rect(r: RECT) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}
fn class(h: HWND) -> String {
    let mut buf = [0; 128];
    let len = unsafe { GetClassNameW(h, &mut buf).max(0) } as usize;
    String::from_utf16_lossy(&buf[..len])
}
fn pid(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}
fn window_rect(h: HWND) -> Result<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r)? };
    Ok(r)
}
fn all_windows(parent: Option<HWND>) -> Result<Vec<HWND>> {
    unsafe extern "system" fn collect(h: HWND, arg: LPARAM) -> BOOL {
        unsafe { (&mut *(arg.0 as *mut Vec<HWND>)).push(h) };
        BOOL(1)
    }
    let mut found = Vec::<HWND>::new();
    let data = LPARAM(&mut found as *mut _ as isize);
    unsafe {
        if let Some(parent) = parent {
            let _ = EnumChildWindows(Some(parent), Some(collect), data);
        } else {
            EnumWindows(Some(collect), data)?;
        }
    }
    Ok(found)
}
fn image_for(p: u32) -> Result<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p)?;
        let mut buf = [0; 2048];
        let mut len = buf.len() as u32;
        let queried =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        CloseHandle(h)?;
        queried?;
        Ok(PathBuf::from(std::ffi::OsString::from_wide(
            &buf[..len as usize],
        )))
    }
}
use std::os::windows::ffi::OsStringExt;

struct Layer {
    h: HWND,
    r: RECT,
    primary: bool,
}
impl Layer {
    fn to_screen(&self, p: POINT) -> POINT {
        point(p.x + self.r.left, p.y + self.r.top)
    }
    fn hits(&self, p: POINT) -> bool {
        inside(self.r, p) && unsafe { WindowFromPoint(p) == self.h }
    }
}
struct Scene {
    exe: PathBuf,
    main: u32,
    owner: HWND,
    native: HWND,
    layers: Vec<Layer>,
    fixture: Value,
    files: [PathBuf; 2],
    available: Vec<POINT>,
}
impl Scene {
    fn connect(manifest: &Path) -> Result<Self> {
        let f: Value = serde_json::from_slice(&fs::read(manifest)?)?;
        let exe = PathBuf::from(f["exe"].as_str().ok_or("Missing frozen executable path")?);
        let release = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../target/desktop-drawing-organizer/release/desktop-drawing.exe");
        if exe.canonicalize()? != release.canonicalize()? {
            return Err("This witness only calls the dedicated production Release path".into());
        }
        let main: u32 = f["main"]
            .as_u64()
            .ok_or("Missing current candidate PID")?
            .try_into()?;
        if image_for(main)?.canonicalize()? != exe.canonicalize()? {
            return Err("Candidate PID does not still identify the frozen EXE".into());
        }
        let (shell, view) = unsafe { desktop()? };
        let owner = unsafe { shell.GetWindow()? };
        let native = unsafe { FindWindowExW(Some(owner), None, w!("SysListView32"), None)? };
        if class(owner) != "SHELLDLL_DefView"
            || pid(native) != pid(unsafe { GetShellWindow() })
            || unsafe { IsWindowVisible(native).as_bool() }
        {
            return Err("Native Explorer is not in the expected takeover state".into());
        }
        let mut layers = Vec::new();
        for h in all_windows(Some(owner))? {
            if class(h) != LAYER || !unsafe { IsWindowVisible(h).as_bool() } {
                continue;
            }
            if pid(h) != main || unsafe { GetParent(h).ok() } != Some(owner) {
                return Err("Unexpected additional desktop layer".into());
            }
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONULL), &mut info) }
                .as_bool()
            {
                return Err("Layer monitor is not verified".into());
            }
            let r = window_rect(h)?;
            if r != info.rcWork {
                return Err("Layer is not on a full monitor work area".into());
            }
            layers.push(Layer {
                h,
                r,
                primary: info.dwFlags & 1 != 0,
            });
        }
        if layers.len() != 2 || layers.iter().filter(|layer| layer.primary).count() != 1 {
            return Err("Expected exactly two owned layers with one primary".into());
        }
        let tag = f["tag"].as_str().ok_or("Missing fixture name")?;
        if !tag
            .strip_prefix("DDLive-")
            .is_some_and(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("Refusing non-fixture names".into());
        }
        let desktop = super::real::read_desktop_dir()?;
        let files = [
            desktop.join(format!("{tag}-A.lnk")),
            desktop.join(format!("{tag}-B.lnk")),
        ];
        for (key, path) in ["a", "b"].iter().zip(&files) {
            if f[*key].as_str().map(Path::new) != Some(path.as_path())
                || !fs::symlink_metadata(path)?.is_file()
            {
                return Err("Fixture source is not at the expected desktop identity".into());
            }
        }
        let mut origin = POINT::default();
        if !unsafe { ClientToScreen(native, &mut origin) }.as_bool() {
            return Err("Could not map native desktop to the screen".into());
        }
        let mut available = Vec::new();
        unsafe {
            let count = view.ItemCount(SVGIO_ALLVIEW)?;
            if !(0..=4096).contains(&count) {
                return Err("Desktop count out of bounds".into());
            }
            for index in 0..count {
                let item = Pidl(view.Item(index)?);
                let loc = view.GetItemPosition(item.0)?;
                available.push(point(loc.x + origin.x, loc.y + origin.y));
            }
        }
        Ok(Self {
            exe,
            main,
            owner,
            native,
            layers,
            fixture: f,
            files,
            available,
        })
    }

    fn snapshot(&self) -> Result<Value> {
        let output = Command::new(&self.exe)
            .args(["--organizer", r#"{"version":1,"op":"snapshot"}"#])
            .creation_flags(CREATE_NO_WINDOW.0)
            .output()?;
        if !output.status.success() {
            return Err("Live organizer snapshot failed".into());
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    }
    fn fixtures(&self, state: &Value) -> Result<[Value; 2]> {
        let rows = state["snapshot"]["items"]
            .as_array()
            .ok_or("No organizer items in live snapshot")?;
        let mut result = [Value::Null, Value::Null];
        for (out, path) in result.iter_mut().zip(&self.files) {
            let mut matching = rows
                .iter()
                .filter(|row| row["source"].as_str().map(Path::new) == Some(path.as_path()));
            let row = matching
                .next()
                .ok_or("Fixture missing from primary organizer")?;
            if matching.next().is_some() {
                return Err("Ambiguous fixture identity".into());
            }
            *out = row.clone();
        }
        Ok(result)
    }
    fn main_layer(&self) -> &Layer {
        self.layers.iter().find(|layer| layer.primary).unwrap()
    }
    fn blank(&self, state: &Value, layer: &Layer) -> Result<POINT> {
        let visible = state["content_visible"]
            .as_bool()
            .ok_or("No shared visibility")?;
        let ui = &state["ui"];
        let mut restrictions = vec![];
        if layer.primary && visible {
            restrictions.extend(
                ui["boxes"]
                    .as_array()
                    .ok_or("No box geometry")?
                    .iter()
                    .map(|item| &item["rect"]),
            );
            for dock in ui["docks"].as_array().ok_or("No Dock geometry")? {
                restrictions.extend([&dock["trigger"], &dock["rest_rect"], &dock["rect"]]);
            }
            restrictions.push(&ui["create"]);
            restrictions.push(&ui["overflow_control"]);
        }
        let mut protected = restrictions
            .into_iter()
            .filter(|value| !value.is_null())
            .map(|value| {
                let r = parse_rect(value)?;
                Ok(RECT {
                    left: r.left + layer.r.left,
                    top: r.top + layer.r.top,
                    right: r.right + layer.r.left,
                    bottom: r.bottom + layer.r.top,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let dpi = unsafe { GetDpiForWindow(layer.h) } as i32;
        if visible && layer.primary {
            let rows = state["snapshot"]["items"]
                .as_array()
                .ok_or("No live items")?;
            // Protect custom loose positions as well as the unchanged native grid.
            for item in rows {
                let pos = &item["position"];
                if pos.is_object() {
                    let x = pos["x"].as_i64().ok_or("Invalid position")? as i32;
                    let y = pos["y"].as_i64().ok_or("Invalid position")? as i32;
                    let p = layer.to_screen(point(x * dpi / 96, y * dpi / 96));
                    protected.push(RECT {
                        left: p.x - 90,
                        right: p.x + 130,
                        top: p.y - 95,
                        bottom: p.y + 150,
                    });
                }
            }
        }
        for p in &self.available {
            protected.push(RECT {
                left: p.x - 84,
                right: p.x + 175,
                top: p.y - 65,
                bottom: p.y + 190,
            });
        }
        let r = layer.r;
        for y in ((r.top + 96)..(r.bottom - 96)).step_by(41) {
            for x in ((r.left + 96)..(r.right - 96)).rev().step_by(43) {
                let cursor = point(x, y);
                if layer.hits(cursor) && !protected.iter().any(|r| inside(*r, cursor)) {
                    return Ok(cursor);
                }
            }
        }
        Err("No exposed and conservatively verified wallpaper blank".into())
    }
}

fn parse_rect(v: &Value) -> Result<RECT> {
    let a = v
        .as_array()
        .filter(|a| a.len() == 4)
        .ok_or("Invalid physical rectangle")?;
    let n = |i: usize| {
        a[i].as_i64()
            .filter(|n| i32::try_from(*n).is_ok())
            .map(|n| n as i32)
            .ok_or("Invalid rectangle coordinate")
    };
    Ok(RECT {
        left: n(0)?,
        top: n(1)?,
        right: n(2)?,
        bottom: n(3)?,
    })
}

struct Frame {
    r: RECT,
    pixels: Vec<u32>,
    width: usize,
    height: usize,
}
impl Frame {
    fn acquire(r: RECT) -> Result<Self> {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if !(4..=4096).contains(&w) || !(4..=4096).contains(&h) {
            return Err("Capture dimensions out of bounds".into());
        }
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return Err("Cannot read display DC".into());
            }
            let mem = CreateCompatibleDC(Some(screen));
            if mem.is_invalid() {
                ReleaseDC(None, screen);
                return Err("Cannot create capture DC".into());
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: 40,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut data = std::ptr::null_mut();
            let result = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut data, None, 0)
                .and_then(|bitmap| {
                    let old = SelectObject(mem, bitmap.into());
                    let captured = BitBlt(
                        mem,
                        0,
                        0,
                        w,
                        h,
                        Some(screen),
                        r.left,
                        r.top,
                        SRCCOPY | CAPTUREBLT,
                    )
                    .map(|()| {
                        std::slice::from_raw_parts(data as *const u32, (w * h) as usize).to_vec()
                    });
                    SelectObject(mem, old);
                    let _ = DeleteObject(bitmap.into());
                    captured
                });
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            Ok(Self {
                r,
                pixels: result?,
                width: w as usize,
                height: h as usize,
            })
        }
    }
    fn color(&self, x: usize, y: usize) -> u32 {
        self.pixels[y * self.width + x] & 0xffffff
    }
    fn marker(&self, layer: &Layer, colors: [u32; 2]) -> Result<Option<POINT>> {
        let mut hits = Vec::<POINT>::new();
        for y in (3..self.height.saturating_sub(15)).step_by(3) {
            for x in 9..self.width.saturating_sub(9) {
                if self.color(x - 1, y) == colors[0]
                    && self.color(x, y) == colors[1]
                    && (y..y + 8).all(|row| {
                        (x - 8..x).all(|col| self.color(col, row) == colors[0])
                            && (x..x + 8).all(|col| self.color(col, row) == colors[1])
                    })
                {
                    let p = point(self.r.left + x as i32, self.r.top + y as i32 + 4);
                    if layer.hits(p) {
                        hits.push(p);
                    }
                }
            }
        }
        let Some(first) = hits.first().copied() else {
            return Ok(None);
        };
        if hits
            .iter()
            .any(|p| (p.x - first.x).abs() > 2 || (p.y - first.y).abs() > 85)
        {
            return Err("Conflicting or duplicated fixture color signatures".into());
        }
        Ok(hits.get(hits.len() / 2).copied())
    }
    fn save_fixture(&self, p: POINT, colors: [u32; 2], path: &Path) -> Result<()> {
        // Write only the accepted two-color pixels, no wallpaper or nearby labels.
        let x = (p.x - self.r.left) as usize;
        let y = (p.y - self.r.top) as usize;
        let mut bmp = Vec::with_capacity(54 + 16 * 8 * 4);
        bmp.extend(b"BM");
        bmp.extend((54u32 + 16 * 8 * 4).to_le_bytes());
        bmp.extend([0; 4]);
        bmp.extend(54u32.to_le_bytes());
        bmp.extend(40u32.to_le_bytes());
        bmp.extend(16i32.to_le_bytes());
        bmp.extend((-8i32).to_le_bytes());
        bmp.extend(1u16.to_le_bytes());
        bmp.extend(32u16.to_le_bytes());
        bmp.extend([0; 24]);
        for row in y - 4..y + 4 {
            for col in x - 8..x + 8 {
                let color = self.color(col, row);
                if !colors.contains(&color) {
                    return Err("Refusing unverified pixel in evidence".into());
                }
                bmp.extend(color.to_le_bytes());
            }
        }
        fs::write(path, bmp)?;
        Ok(())
    }
}

pub(super) fn run(manifest: &Path, action: &str) -> Result<()> {
    if action != "observe" {
        return Err("Only a read-only live observation is available".into());
    }
    let scene = Scene::connect(manifest)?;
    let state = scene.snapshot()?;
    let fixture = scene.fixtures(&state)?;
    let primary = scene.main_layer();
    let frame = Frame::acquire(primary.r)?;
    let taskbars = all_windows(None)?
        .into_iter()
        .filter(|h| {
            ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&class(*h).as_str())
                && unsafe { IsWindowVisible(*h).as_bool() }
                && pid(*h) == pid(scene.native)
        })
        .map(|h| (class(h), h.0 as usize))
        .collect::<Vec<_>>();
    let mut markers = vec![];
    for (i, (caption, colors)) in [("a", A_RGB), ("b", B_RGB)].into_iter().enumerate() {
        let marker = frame.marker(primary, colors)?;
        if let Some(p) = marker {
            frame.save_fixture(
                p,
                colors,
                &manifest.with_file_name(format!("{}-{caption}.bmp", scene.main)),
            )?;
        }
        markers.push(json!({"role": caption, "row": fixture[i], "rgb_hit_screen": marker.map(|p| [p.x,p.y])}));
    }
    let tag = scene.fixture["tag"].as_str().ok_or("Missing fixture tag")?;
    let ours = state["snapshot"]["boxes"]
        .as_array()
        .ok_or("No box list")?
        .iter()
        .filter(|b| {
            b["title"]
                .as_str()
                .is_some_and(|title| title.starts_with(tag))
        })
        .cloned()
        .collect::<Vec<_>>();
    let owned_geom = ["boxes", "docks"].map(|key| {
        state["ui"][key]
            .as_array()
            .unwrap()
            .iter()
            .filter(|geom| ours.iter().any(|panel| panel["id"] == geom["id"]))
            .cloned()
            .collect::<Vec<_>>()
    });
    println!(
        "{}",
        json!({
            "owner": scene.owner.0 as usize, "pid": scene.main,
            "layers": scene.layers.iter().map(|layer|json!({
                "hwnd":layer.h.0 as usize,"primary":layer.primary,"work":rect(layer.r),
                "verified_blank_screen":scene.blank(&state,layer).ok().map(|p|[p.x,p.y])
            })).collect::<Vec<_>>(),
            "taskbars":taskbars,"revision":state["snapshot"]["revision"],"shown":state["content_visible"],
            "visibility_layers":state["visibility_layers"],"create":state["ui"]["create"],
            "fixtures":markers,"owned_containers":ours,"owned_boxes":owned_geom[0],"owned_docks":owned_geom[1]
        })
    );
    Ok(())
}
