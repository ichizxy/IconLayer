//! Manual desktop review. Resolve the immutable first frame in the owner,
//! before mounting or hiding anything. No sample placement or file commands.
use super::*;
use crate::{
    model::{Desktop, Frame, Point, Rect},
    render::Canvas,
    shell::{Images, Kind},
};

pub(super) const CLASS: PCWSTR = w!("RustIconLayer.DesktopReview.Supervisor.v1");
pub(super) const LOAD: Duration = Duration::from_secs(20);
pub(super) const BLOCKED: &str = "未能确认真实图标或桌面宿主内的命中点";
const HEARTBEAT: PCWSTR = w!("RustIconLayer.DesktopReview.Pulse.v1");
const SILENCE_MS: usize = 5000;

// These are the exact mailbox and layer bound by the guard, never windows
// found by title. Each process writes its own pulse on its main thread.
pub(super) fn pulse(hwnd: HWND) -> AppResult<()> {
    let stamp = (tick() as usize).max(1);
    unsafe { SetPropW(hwnd, HEARTBEAT, Some(HANDLE(stamp as _))) }.map_err(error)
}

fn fresh(stamp: usize, now: usize) -> bool {
    stamp != 0 && now.wrapping_sub(stamp) < SILENCE_MS
}

pub(super) fn alive(hwnd: HWND) -> bool {
    let stamp = unsafe { GetPropW(hwnd, HEARTBEAT) }.0 as usize;
    fresh(stamp, tick() as usize)
}

// Inspect the buffer submitted to UpdateLayeredWindow, not the Shell cache
// or screen contents. Empty hit-test pixels have alpha 1, not zero.
fn icon_pixels(canvas: &mut Canvas, icon: Rect) -> AppResult<(usize, usize)> {
    let bounds = canvas.bounds;
    if icon.left < bounds.left
        || icon.top < bounds.top
        || icon.right > bounds.right
        || icon.bottom > bounds.bottom
        || icon.left >= icon.right
        || icon.top >= icon.bottom
    {
        return Err("首个审阅图标超出提交区域".into());
    }
    let stride = canvas.dib.w;
    let pixels = canvas.dib.pixels();
    let (mut visible, mut opaque) = (0, 0);
    for y in icon.top..icon.bottom {
        let start = ((y - bounds.top) * stride + (icon.left - bounds.left)) as usize;
        for pixel in &pixels[start..start + (icon.right - icon.left) as usize] {
            visible += usize::from(pixel >> 24 > 1);
            opaque += usize::from(pixel >> 24 == 255);
        }
    }
    Ok((visible, opaque))
}

impl Permit {
    pub(crate) fn verify_frame(&self, state: &mut window::State, phase: &str) -> AppResult<()> {
        if !self.real_icons() {
            return Ok(());
        }
        let point = self.points.ok_or(BLOCKED)?.icon;
        let id = state.desktop.hit(point).ok_or(BLOCKED)?;
        let icon = state.desktop.icon_frame(id).icon;
        let (visible, opaque) = icon_pixels(&mut state.canvas, icon)?;
        println!(
            r#"{{"trial":"submitted-icon","phase":"{phase}","rect":[{},{},{},{}],"visible_pixels":{visible},"opaque_pixels":{opaque}}}"#,
            icon.left, icon.top, icon.right, icon.bottom,
        );
        if visible == 0 {
            return Err("提交的审阅图标为空，取消接管".into());
        }
        Ok(())
    }
}

// Use the direct child stack of the bound Explorer view. An unrelated
// foreground application affects the screen observation, not this test.
fn view_hit(view: HWND, child: HWND, p: Point) -> bool {
    let at = POINT { x: p.x, y: p.y };
    let Ok(local) = layer_destination(child, at) else {
        return false;
    };
    unsafe {
        GetParent(child).ok() == Some(view)
            && ChildWindowFromPointEx(
                view,
                local,
                CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
            ) == child
    }
}

impl Witness {
    pub(super) fn require_view(self, host: Host, child: HWND) -> AppResult<()> {
        if !host.available_with(Some(child))
            || !unsafe { IsWindowVisible(child) }.as_bool()
            || !view_hit(host.view, child, self.icon)
            || !view_hit(host.view, child, self.blank)
        {
            return Err(BLOCKED.into());
        }
        Ok(())
    }

    pub(super) fn log_review(self, phase: &str, host: Host, child: HWND) -> AppResult<()> {
        let checked = self.require_view(host, child);
        let (icon, blank) = self.points();
        let icon_hit = unsafe { WindowFromPoint(icon) } == child;
        let blank_hit = unsafe { WindowFromPoint(blank) } == child;
        println!(
            r#"{{"trial":"hit","phase":"{phase}","icon":[{},{}],"blank":[{},{}],"host_both":{},"screen_icon":{icon_hit},"screen_blank":{blank_hit},"both":{}}}"#,
            icon.x,
            icon.y,
            blank.x,
            blank.y,
            checked.is_ok(),
            icon_hit && blank_hit
        );
        checked
    }

    fn review(
        desktop: &Desktop,
        frames: &[Frame],
        in_view: impl Fn(Point) -> bool,
    ) -> Option<Self> {
        let icon = frames.iter().find_map(|f| {
            let r = f.icon;
            let p = Point {
                x: r.left + (r.right - r.left) / 2,
                y: r.top + (r.bottom - r.top) / 2,
            };
            (desktop.in_work_area(p) && in_view(p) && desktop.hit(p) == Some(f.id)).then_some(p)
        })?;
        // A sparse or free-position Explorer layout can leave its first
        // cell empty. Test real hits, not a presumed occupied prefix.
        let gutters = frames.iter().map(|f| Point {
            x: f.bounds.right,
            y: f.icon.top,
        });
        let blank = desktop
            .grid_centers()
            .chain(gutters)
            .find(|&p| desktop.in_work_area(p) && desktop.hit(p).is_none() && in_view(p))?;
        Some(Self { icon, blank })
    }

    pub(super) fn validate_review(self, desktop: &Desktop) -> AppResult<()> {
        if !desktop.in_work_area(self.icon)
            || !desktop.in_work_area(self.blank)
            || !desktop
                .hit(self.icon)
                .is_some_and(|id| desktop.icon_frame(id).icon.contains(self.icon))
            || desktop.hit(self.blank).is_some()
        {
            return Err("真实图标或空白命中不符".into());
        }
        Ok(())
    }
}

fn load_icons(
    parent: &Kernel,
    images: &mut Images,
    frames: &[Frame],
    items: usize,
) -> AppResult<()> {
    if frames.is_empty() || frames.len() != items {
        println!(r#"{{"trial":"desktop-icons","items":{items},"status":"blocked"}}"#);
        return Err("没有可供审阅的完整桌面图标布局".into());
    }
    let start = Instant::now();
    loop {
        // Refill the bounded production queue as batches finish. Never
        // submit the stock placeholder as a successful desktop frame.
        images.poll();
        images.prepare(frames);
        let (mut icons, mut folders, mut pending) = (0, 0, 0);
        for f in frames {
            match images.kind(f.id, f.icon.right - f.icon.left) {
                Some(Kind::Icon) => icons += 1,
                Some(Kind::Thumbnail) if images.is_local_folder(f.id) => {
                    icons += 1;
                    folders += 1;
                }
                None => pending += 1,
                _ => {}
            }
        }
        if pending == 0 || start.elapsed() >= LOAD {
            let status = if icons == items { "ready" } else { "blocked" };
            println!(
                r#"{{"trial":"desktop-icons","items":{items},"icons":{icons},"folder_previews":{folders},"pending":{pending},"fallback":{},"status":"{status}"}}"#,
                items - icons - pending
            );
            if icons != items {
                return Err("未能加载全部桌面项目的 Shell 图标".into());
            }
            return Ok(());
        }
        parent.wait_alive(15)?;
    }
}

pub(super) fn prepare(
    parent: &Kernel,
    host: Host,
    state: &mut window::State,
) -> AppResult<Witness> {
    let frames = state.desktop.frames();
    let count = state.items().len();
    load_icons(parent, &mut state.images, &frames, count)?;
    desktop_matches(false)?;
    let pair = Witness::review(&state.desktop, &frames, |p| {
        view_hit(host.view, host.native, p)
    })
    .ok_or(BLOCKED)?;
    pair.validate_review(&state.desktop)?;
    pair.require_view(host, host.native)?;
    Ok(pair)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Screen;

    #[test]
    fn host_hit_checks_the_expected_child_even_off_screen() -> AppResult<()> {
        // A message-only parent cannot show on the user's desktop.
        struct Root(HWND);
        impl Drop for Root {
            fn drop(&mut self) {
                let _ = unsafe { DestroyWindow(self.0) };
            }
        }
        let make = |parent, x, style| unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                None,
                style,
                x,
                0,
                120,
                100,
                Some(parent),
                None,
                None,
                None,
            )
            .map_err(error)
        };
        let view = Root(make(HWND_MESSAGE, -300, WS_CHILD | WS_VISIBLE)?);
        let native = make(view.0, 0, WS_CHILD | WS_VISIBLE)?;
        let layer = make(view.0, 0, WS_CHILD)?;
        let mut at = POINT { x: 40, y: 40 };
        unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(view.0, &mut at) }
            .ok()
            .map_err(error)?;
        let p = Point { x: at.x, y: at.y };
        assert!(view_hit(view.0, native, p));
        assert!(!view_hit(view.0, layer, p));
        assert!(!view_hit(view.0, native, Point { x: p.x + 200, ..p }));
        unsafe {
            let _ = ShowWindow(native, SW_HIDE);
            let _ = ShowWindow(layer, SW_SHOWNOACTIVATE);
        }
        assert!(view_hit(view.0, layer, p));
        assert!(!view_hit(view.0, native, p));
        assert!(!view_hit(native, layer, p));
        Ok(())
    }

    #[test]
    fn manual_review_is_distinct_and_has_no_elapsed_deadline() {
        let review = Case::Review;
        assert!(!review.private() && review.layered() && review.scope(42) == Scope::Desktop);
        assert!(review.limit().is_none());
        assert!(review.samples("", false).unwrap().is_none());
        for sample in [Case::Desktop, Case::Preview]
            .into_iter()
            .chain(private::CASES)
        {
            assert!(sample.limit().is_some());
            assert_ne!(sample.mailbox_class(), review.mailbox_class());
        }
        assert_eq!(Case::Desktop.limit(), Some(Duration::from_secs(15)));
    }

    #[test]
    fn progress_not_session_age_controls_recovery() {
        for now in [15_000, 19_000, 60_000, 64_000, 86_400_000, usize::MAX] {
            assert!(fresh(now - 250, now));
            assert!(!fresh(now - SILENCE_MS, now));
            assert!(!fresh(0, now));
        }
        assert!(fresh(usize::MAX - 100, 120));
    }

    fn desktop(count: usize) -> AppResult<Desktop> {
        Desktop::new(vec![Screen {
            id: "monitor".into(),
            work: Rect {
                left: -1000,
                top: -200,
                right: -100,
                bottom: 500,
            },
            physical_dpi: 144,
            dpi: 144,
            line_px: 24,
            labels: vec![vec!["item".into()]; count],
            checkboxes: false,
        }])
    }

    #[test]
    fn review_checks_the_submitted_icon_not_hit_alpha_or_nearby_pixels() -> AppResult<()> {
        let bounds = Rect {
            left: -600,
            top: -100,
            right: 900,
            bottom: 500,
        };
        let mut canvas = Canvas::new(bounds, crate::render::Background::Transparent)?;
        let icon = Rect {
            left: -3,
            top: 7,
            right: 2,
            bottom: 9,
        };
        let pixels = canvas.dib.pixels();
        pixels.fill(0x01000000);
        let first = 107 * 1500 + 597;
        pixels[first - 1] = 0xff123456;
        pixels[first + 5] = 0xff123456;
        assert_eq!(icon_pixels(&mut canvas, icon)?, (0, 0));
        canvas.dib.pixels()[first] = 0x80003020;
        canvas.dib.pixels()[first + 1500 + 4] = 0xff123456;
        assert_eq!(icon_pixels(&mut canvas, icon)?, (2, 1));
        assert!(icon_pixels(&mut canvas, Rect { left: -601, ..icon }).is_err());
        Ok(())
    }

    #[test]
    fn review_requires_shell_icons_not_empty_pending_or_fallback_frames() -> AppResult<()> {
        // Exercise the real STA with the test executable, not a personal file.
        let _com = shell::Apartment::enter()?;
        let parent = Kernel::sibling(id())?;
        let path = std::env::current_exe().unwrap();
        let bound = snapshot::Bound::capture(&path)?;
        let stale = snapshot::Bound::item(path.into_os_string(), None);
        let frames = desktop(2)?.frames();
        let mut images = Images::review(vec![bound, stale], true)?;
        assert!(load_icons(&parent, &mut images, &[], 0).is_err());
        let one = desktop(1)?;
        let icon = one.frames()[0].icon;
        load_icons(&parent, &mut images, &one.frames(), 1)?;
        let mut canvas = Canvas::new(icon, crate::render::Background::Transparent)?;
        canvas.draw(&one, &mut images, false)?;
        let (drawn, opaque) = icon_pixels(&mut canvas, icon)?;
        assert!(drawn > 0 && opaque > 0);
        assert!(load_icons(&parent, &mut images, &frames, 2).is_err());
        let px = frames[0].icon.right - frames[0].icon.left;
        assert_eq!(images.kind(0, px), Some(Kind::Icon));
        assert_eq!(images.kind(1, px), Some(Kind::Fallback));
        Ok(())
    }

    #[test]
    fn review_allows_native_folder_art_but_not_document_previews() -> AppResult<()> {
        use crate::{
            fixture,
            pixels::Image,
            render::Background,
            snapshot::{Bound, Source},
        };
        use std::{collections::HashMap, fs};

        let _com = shell::Apartment::enter()?;
        let parent = Kernel::sibling(id())?;
        let root = fixture::fresh_dir("folder-icons")?;
        let dir = root.join("view");
        let album = dir.join("Album");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&album).unwrap();
        let photo = root.join("coast.png");
        let text = root.join("note.txt");
        fixture::landscape(fixture::PHOTO).save(&photo)?;
        fs::write(&text, b"Hello").unwrap();

        let item = crate::Item {
            name: "Album".into(),
            source: album.clone().into(),
        };
        let mut source = Source::new(&[item], false)?;
        let first = source.read().pop().unwrap();
        let mut folder = source.bind(&first.item, first.version);
        let mut live = Images::bound(vec![folder.clone()], true)?;
        let one = desktop(1)?;
        let frames = one.frames();
        let icon = frames[0].icon;
        let px = icon.right - icon.left;
        let mut canvas = Canvas::new(icon, Background::Solid(0xff2d4a6f))?;
        // Exercise the same directory reconciliation, cache remap and
        // retained canvas as the periodic desktop refresh, with no HWND.
        let mut capture = |live: &mut Images| -> AppResult<Vec<u32>> {
            load_icons(&parent, live, &frames, 1)?;
            canvas.draw(&one, live, false)?;
            Ok(canvas.dib.pixels().to_vec())
        };
        let empty = capture(&mut live)?;
        let mut refresh = |live: &mut Images| -> AppResult<Vec<u32>> {
            let old = HashMap::from([(folder.source.clone(), folder.version.unwrap())]);
            let row = source.reconcile(&old).pop().unwrap();
            folder = source.bind(&row.item, row.version);
            live.replace(vec![folder.clone()], &[Some(0)]);
            assert_eq!(live.kind(0, px), None, "stale folder cached after change");
            capture(live)
        };
        fs::rename(&text, album.join("note.txt")).unwrap();
        let document = refresh(&mut live)?;
        fs::rename(&photo, album.join("coast.png")).unwrap();
        let mixed = refresh(&mut live)?;
        if live.kind(0, px) == Some(Kind::Thumbnail) {
            assert!(empty != mixed, "folder thumbnail not painted");
        }

        let both = desktop(2)?.frames();
        let sources = vec![
            Bound::capture(&album)?,
            Bound::capture(&album.join("coast.png"))?,
        ];
        let mut review = Images::review(sources.clone(), true)?;
        load_icons(&parent, &mut review, &both, 2)?;
        assert_eq!(review.kind(1, px), Some(Kind::Icon));
        assert_eq!(review.kind(0, px), live.kind(0, px));
        assert!(review.peek(0, px).data == live.peek(0, px).data);
        let mut icons = Images::review(sources.clone(), false)?;
        load_icons(&parent, &mut icons, &both, 2)?;
        assert_eq!(icons.kind(0, px), Some(Kind::Icon));
        let mut unrestricted = Images::bound(sources, true)?;
        let result = load_icons(&parent, &mut unrestricted, &both, 2);
        assert_eq!(
            result.is_err(),
            unrestricted.kind(1, px) == Some(Kind::Thumbnail)
        );

        fs::rename(album.join("coast.png"), &photo).unwrap();
        fs::rename(album.join("note.txt"), &text).unwrap();
        let cleared = refresh(&mut live)?;
        assert!(empty == cleared);
        let mut captures = Image {
            w: px * 4,
            h: px,
            data: Vec::new(),
        };
        for start in (0..empty.len()).step_by(px as usize) {
            for patch in [&empty, &document, &mixed, &cleared] {
                captures.data.extend(&patch[start..start + px as usize]);
            }
        }
        captures.save(&root.join("frames.png"))?;
        println!(
            "folder-icons fixture={} content_changed={}",
            fixture::evidence(&root),
            empty != mixed
        );
        Ok(())
    }

    #[test]
    fn review_finds_an_early_hole_in_a_sparse_layout() -> AppResult<()> {
        let mut desktop = desktop(1)?;
        let first = desktop.grid_centers().next().unwrap();
        let last = desktop.grid_centers().last().unwrap();
        desktop.anchor_sample(last)?;
        let frames = desktop.frames();
        let pair = Witness::review(&desktop, &frames, |p| {
            p == first || desktop.hit(p).is_some()
        })
        .ok_or(BLOCKED)?;
        pair.validate_review(&desktop)?;
        assert_eq!(pair.blank, first);
        assert_eq!(desktop.frames(), frames);
        Ok(())
    }

    #[test]
    fn review_uses_an_icon_in_the_host_without_rearranging_any_rows() -> AppResult<()> {
        let desktop = desktop(7)?;
        let frames = desktop.frames();
        assert!(Witness::review(&desktop, &[], |_| true).is_none());
        assert!(Witness::review(&desktop, &frames, |_| false).is_none());
        assert!(Witness::review(&desktop, &frames, |p| desktop.hit(p).is_some()).is_none());
        let pair = Witness::review(&desktop, &frames, |p| {
            desktop.hit(p).is_none_or(|id| id == 5)
        })
        .unwrap();
        pair.validate_review(&desktop)?;
        assert_eq!(desktop.hit(pair.icon), Some(5));
        assert!(pair.validate(&desktop).is_err());
        assert!(
            Witness {
                blank: pair.icon,
                ..pair
            }
            .validate_review(&desktop)
            .is_err()
        );
        assert_eq!(frames, desktop.frames());
        Ok(())
    }
}
