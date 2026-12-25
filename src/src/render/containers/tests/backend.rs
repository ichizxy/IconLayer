use super::*;
use crate::render::Wallpaper;
use std::{rc::Rc, sync::Arc};
use ui_core::material::{Backend, BackendError, Background as Light, Draw, Target};

const INK: u32 = 0xffc407de;

// Deliberately different from Cpu: fill the face with a single filtered
// sample (or a conspicuous colour if no light is bound).
struct Probe {
    calls: Rc<Cell<usize>>,
    fail: Option<(usize, BackendError)>,
}

impl Backend for Probe {
    fn draw(&mut self, target: Target<'_>, draw: Draw<'_, Light<'_>>) -> Result<(), BackendError> {
        let n = self.calls.get() + 1;
        self.calls.set(n);
        let failure = self.fail.filter(|(at, _)| *at == n).map(|(_, e)| e);
        if failure == Some(BackendError::Unavailable) {
            return Err(BackendError::Unavailable);
        }
        let face = draw.contour.bounds.intersection(draw.area).unwrap();
        let p = center(face);
        let mut ink = [INK];
        if let Some((light, _)) = draw.background {
            if let Light::Underlay { clear, .. } = light {
                assert_eq!(clear, 0x01000000);
            }
            target.read_light(light, rect(p.x, p.y, 1, 1), &mut ink, &mut Vec::new());
        }
        let mut paint = Paint::new(target.bounds, draw.area, target.pixels);
        if failure == Some(BackendError::Lost) {
            paint.dot(p.x, p.y, INK);
            return Err(BackendError::Lost);
        }
        paint.fill(face, ink[0]);
        Ok(())
    }
}

fn install(canvas: &mut Canvas, fail: Option<(usize, BackendError)>) -> Rc<Cell<usize>> {
    let calls = Rc::new(Cell::new(0));
    canvas.set_surface_backend(Some(Box::new(Probe {
        calls: calls.clone(),
        fail,
    })));
    calls
}

fn scene() -> AppResult<(Desktop, Rect)> {
    let area = rect(-24, -16, 896, 352);
    let ms = [monitor(area, 96)];
    let mut d = sample(&ms, &["晚风", "海岸"])?;
    let mut ws = Workspace::default();
    for (item, x) in [32, 516].into_iter().enumerate() {
        let id = ws.create(Layout::Grid, "收藏", placement(&ms[0], x, 40, 348, 240))?;
        let tab = ws.panel(id).unwrap().active;
        ws.move_items(d.layout_items(), &[item], Some(tab), 0)?;
    }
    d.board = Board::new(ws, d.layout_items(), &ms, false);
    d.board.set_design(Design::Day);
    d.sync_board();
    d.select_item(0);
    Ok((d, area))
}

#[test]
fn swapping_a_stationary_canvas_repaints_and_unavailable_devices_retire() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (d, area) = scene()?;
        let mut images = Images::stock()?;
        let mut c = Canvas::new(area, Background::Transparent)?;
        c.draw(&d, &mut images, true)?;
        let cpu = c.dib.image();
        assert!(c.submitted(c.layer_frame()));

        let calls = install(&mut c, None);
        c.draw(&d, &mut images, true)?;
        assert_eq!(calls.get(), 2);
        assert_eq!(c.layer_frame().dirty, Some(area));
        assert_eq!(c.dib.pixels()[0], 0x01000000);
        assert!(c.dib.pixels().contains(&INK));
        assert!(c.dib.pixels() != cpu.data);
        c.set_surface_backend(None);
        c.draw(&d, &mut images, true)?;
        assert!(c.dib.pixels() == cpu.data);

        let unavailable = install(&mut c, Some((1, BackendError::Unavailable)));
        c.draw(&d, &mut images, true)?;
        assert_eq!(unavailable.get(), 1);
        assert_eq!(Rc::strong_count(&unavailable), 1);
        assert!(c.dib.pixels() == cpu.data);
        Ok(())
    })
}

#[test]
fn partial_loss_during_a_clipped_update_replays_all_layers_in_the_same_frame() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (d, area) = scene()?;
        let mut images = Images::stock()?;
        let mut c = Canvas::new(area, Background::Transparent)?;
        c.editing = Some(crate::render::Editing::Desktop(1));
        let hit = center(d.board.slot(0).unwrap().icon);
        assert_eq!(d.hit(hit), Some(0));
        let frames = d.frames();
        assert!(frames.iter().any(|f| f.id == 0 && f.focused));
        let left = d.board.frames()[0].bounds;
        let p = center(left);
        let at = ((p.y - area.top) * w(area) + p.x - area.left) as usize;
        let base = 0xff05132f;
        let light = |color| {
            let (cols, rows) = (w(area) / 8, h(area) / 8);
            let mut pixels = vec![base; (cols * rows) as usize];
            pixels[(((p.y - area.top) / 8) * cols + (p.x - area.left) / 8) as usize] = color;
            Arc::new(Wallpaper::new(area, cols as usize, rows as usize, pixels).unwrap())
        };
        let calls = install(&mut c, Some((4, BackendError::Lost)));
        assert!(c.set_wallpaper(Some(light(base))));
        c.draw(&d, &mut images, true)?;
        assert_eq!(c.dib.pixels()[at], base);
        assert!(c.submitted(c.layer_frame()));
        assert!(c.set_wallpaper(Some(light(0xffffffff))));
        c.draw(&d, &mut images, true)?;
        let clip = c.layer_frame().dirty.unwrap();
        assert_eq!(clip.intersection(left), Some(clip));
        assert!(clip.contains(p) && w(clip) < w(left));
        assert_eq!(calls.get(), 3);
        assert_ne!(c.dib.pixels()[at], base);
        assert_eq!(c.dib.pixels()[at - w(clip) as usize], base);

        assert!(c.submitted(c.layer_frame()));
        let latest = light(0xff007ace);
        assert!(c.set_wallpaper(Some(latest.clone())));
        c.draw(&d, &mut images, true)?;
        assert_eq!(calls.get(), 4);
        assert_eq!(Rc::strong_count(&calls), 1);
        assert_eq!(c.layer_frame().dirty, Some(area));
        let mut cpu = Canvas::new(area, Background::Transparent)?;
        cpu.editing = Some(crate::render::Editing::Desktop(1));
        assert!(cpu.set_wallpaper(Some(latest)));
        cpu.draw(&d, &mut images, true)?;
        assert!(c.dib.pixels() == cpu.dib.pixels());
        assert_eq!(c.editing, Some(crate::render::Editing::Desktop(1)));
        assert_eq!(d.hit(hit), Some(0));
        assert!(d.frames() == frames);
        assert!(c.submitted(c.layer_frame()));
        c.draw(&d, &mut images, true)?;
        assert!(c.layer_frame().dirty.is_none());
        Ok(())
    })
}

#[test]
fn loss_in_the_second_exposure_discards_both_cached_skies() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (d, area) = scene()?;
        let mut images = Images::stock()?;
        let mut c = Canvas::new(area, Background::Preview)?;
        let mut cpu = Canvas::new(area, Background::Preview)?;
        let calls = install(&mut c, Some((4, BackendError::Lost)));
        c.draw_preview(&d, &mut images, true, 0)?;
        cpu.draw_preview(&d, &mut images, true, 0)?;
        assert!(c.dib.pixels() != cpu.dib.pixels());
        for light in [107, 231, 255, 0] {
            c.draw_preview(&d, &mut images, true, light)?;
            cpu.draw_preview(&d, &mut images, true, light)?;
            assert_eq!(calls.get(), 4);
            assert!(c.dib.pixels() == cpu.dib.pixels(), "daylight={light}");
        }
        Ok(())
    })
}
