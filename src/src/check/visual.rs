//! Repeatable render checks on the private worker. Never enumerate desktop
//! items or capture a screen. All PNGs come from our own DIBs / client area.
mod matrix;
#[cfg(test)]
mod motion;
mod overlay;
mod scene;

#[cfg(test)]
mod settings;

use super::{Frame, Kind, Layout, Monitor, Point, Probe, Rect, Window, center, input};
use crate::{
    AppResult, Item,
    fixture::{self, ShellSamples},
    model::{Desktop, Mods},
    pixels::{Dib, Image},
    render::{Background, Canvas, Contrast},
    shell::{Images, error},
    snapshot::Bound,
};
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const FOLDER: usize = 0;
const LINK: usize = 1;
const EXE: usize = 2;
const PHOTO: usize = 3;
const LONG: usize = 4;
const UNICODE: usize = 5;
const MISSING: usize = 6;
const DPI: [u32; 5] = [96, 120, 144, 168, 192];
pub(crate) const NEEDS_OVERLAY: &str = "requires_visible_shell_overlay";
pub(crate) const BLOCKED_EXIT: u8 = 78;

fn samples(f: &ShellSamples) -> AppResult<Vec<Item>> {
    let item = |name: &str| Item {
        name: name.into(),
        source: f.dir.join(name).into(),
    };
    let photo = item("海岸.png");
    // Two known colours distinguish a content thumbnail from a PNG type icon.
    let data = (0..192 * 192)
        .map(|i| {
            if i / 192 > 100 - (i % 192) / 4 {
                0xffe34d3c
            } else {
                0xff199bcc
            }
        })
        .collect();
    Image {
        w: 192,
        h: 192,
        data,
    }
    .write(new_file(Path::new(&photo.source))?)?;
    let long = item(fixture::LONG);
    let unicode = item("Cafe\u{301}🚲.txt");
    for i in [&long, &unicode] {
        new_file(Path::new(&i.source))?
            .write_all(b"Visual test\r\n")
            .map_err(|_| "写入样本失败")?;
    }
    Ok(vec![
        f.items[super::actions::FOLDER].clone(),
        f.items[super::actions::LINK].clone(),
        f.items[super::actions::EXE].clone(),
        photo,
        long,
        unicode,
        item(fixture::MISSING_NAME),
    ])
}

fn new_file(path: &Path) -> AppResult<File> {
    File::create_new(path).map_err(|_| "无法独占新建证据或样本".into())
}

#[derive(Default)]
struct Report {
    dir: PathBuf,
    simulate_no_overlay: bool,
    failed: usize,
    blocked: Option<&'static str>,
}
impl Report {
    // These fields contain only fixed test identifiers and numeric measurements,
    // never paths, system error strings, device names or Shell display labels.
    fn check(
        &mut self,
        case: &str,
        expect: &str,
        actual: String,
        evidence: &str,
        ok: bool,
        reason: &'static str,
    ) {
        let (status, reason) = if ok {
            ("pass", "")
        } else if matches!(reason, input::NEEDS_SCREENS | NEEDS_OVERLAY) {
            self.blocked.get_or_insert(reason);
            ("blocked", reason)
        } else {
            self.failed += 1;
            ("fail", reason)
        };
        println!(
            r#"{{"check":"visual","case":"{case}","expect":"{expect}","actual":"{actual}","status":"{status}","reason":"{reason}","evidence":"{evidence}"}}"#
        );
    }

    fn save(&self, name: &str, image: &Image) -> AppResult<()> {
        image.write(new_file(&self.dir.join(name))?)
    }

    fn result(&self) -> AppResult<()> {
        // A blocked comparison must never hide a real regression elsewhere.
        if self.failed > 0 {
            Err(format!("{} 项视觉检查失败", self.failed))
        } else if let Some(reason) = self.blocked {
            Err(reason.into())
        } else {
            Ok(())
        }
    }
}

fn warm(images: &mut Images, count: usize, sizes: &[i32]) -> AppResult<()> {
    let deadline = Instant::now() + Duration::from_secs(15);
    for &size in sizes {
        for id in 0..count {
            images.get(id, size);
        }
    }
    loop {
        images.poll();
        if sizes
            .iter()
            .all(|&size| (0..count).all(|id| images.kind(id, size).is_some()))
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("Shell 视觉样本取图超时".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn rect(w: i32, h: i32) -> Rect {
    Rect {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    }
}

fn width(r: Rect) -> i32 {
    r.right - r.left
}
fn height(r: Rect) -> i32 {
    r.bottom - r.top
}

fn crop(image: &Image, r: Rect) -> Image {
    let data = (r.top..r.bottom)
        .flat_map(|y| {
            let start = (y * image.w + r.left) as usize;
            image.data[start..start + width(r) as usize].iter().copied()
        })
        .collect();
    Image {
        w: width(r),
        h: height(r),
        data,
    }
}

// A contact sheet retains source pixels one-to-one. Never resize a crop to
// match an expectation: tile width and height are the observed extents.
fn row(tiles: &[Image]) -> Image {
    let w = tiles.iter().map(|tile| tile.w).sum();
    let h = tiles.iter().map(|tile| tile.h).max().unwrap();
    let mut data = vec![0xff242626; (w * h) as usize];
    let mut left = 0;
    for tile in tiles {
        for y in 0..tile.h {
            let dst = ((y * w) as usize + left)..((y * w + tile.w) as usize + left);
            data[dst]
                .copy_from_slice(&tile.data[(y * tile.w) as usize..((y + 1) * tile.w) as usize]);
        }
        left += tile.w as usize;
    }
    Image { w, h, data }
}

fn inspect(report: &mut Report, items: &[Item]) -> AppResult<()> {
    let native = super::reference::compare(&items[FOLDER], &report.dir);
    report.check(
        "native-144",
        "SysListView32 equal bounds; RGB delta <=2 and MAE <4 on both rows",
        format!("paired={}", native.is_ok()),
        "native-vs-preview.png",
        native.is_ok(),
        "reference_failed_see_pair_and_log",
    );

    let layout = Layout::physical()?;
    for (i, m) in layout.monitors.iter().enumerate() {
        let r = m.work;
        println!(
            r#"{{"environment":"physical_work_area","screen":{i},"rect":[{},{},{},{}],"dpi":{}}}"#,
            r.left, r.top, r.right, r.bottom, m.dpi
        );
    }
    let p = Probe {
        window: Window::new(items.to_vec(), false)?,
        dir: &report.dir,
    };
    p.show()?;
    p.ready()?;
    p.capture("preview.png")?;
    p.no_error()?;
    let preview_matches = p.window.state.borrow().items() == items;
    drop(p);
    report.check(
        "private-hwnd",
        "same objects in WM_PRINTCLIENT preview",
        format!("objects={}", items.len()),
        "preview.png",
        preview_matches,
        "sample_mismatch",
    );

    let mut images = Images::new(items, true)?;
    let sizes = DPI.map(|dpi| (dpi / 2) as i32);
    warm(&mut images, items.len(), &sizes)?;
    for dpi in DPI {
        scene::inspect(report, items, &mut images, dpi)?;
    }
    matrix::inspect(report, items, &mut images, layout)
}

pub(crate) fn run(simulate_no_overlay: bool) -> AppResult<()> {
    verify!(crate::session::isolated());
    let dir = fixture::fresh_dir("visual")?;
    let _lease = Bound::directory(&dir)?.lock_directory()?;
    let f = ShellSamples::create(false)?;
    let items = samples(&f)?;
    println!(
        r#"{{"check":"visual","os":"windows","environment":"private_sta","fixture":"target/{}","root":"target/{}","screen_capture":false,"dpi_resolution_grid":"simulated","dwm_off":"software_AlphaBlend_only","high_contrast":"injected_palette","simulate_no_overlay":{simulate_no_overlay}}}"#,
        f.dir.file_name().unwrap().to_string_lossy(),
        dir.file_name().unwrap().to_string_lossy()
    );
    let mut report = Report {
        dir,
        simulate_no_overlay,
        ..Default::default()
    };
    if let Err(e) = inspect(&mut report, &items) {
        report.check(
            "suite",
            "complete matrix",
            "incomplete".into(),
            "",
            false,
            "setup_render_or_write_error",
        );
        return Err(e);
    }
    report.result()
}
