//! Transfer the retained DIB's pending damage to the layered HWND.
use super::*;
use crate::{model::Rect, render::LayerFrame};

fn source_rect(bounds: Rect, r: Rect) -> RECT {
    // prcDirty is in the source DC. Negative desktop origins and the
    // parent's client offset affect pptDst, never this rectangle.
    RECT {
        left: r.left - bounds.left,
        top: r.top - bounds.top,
        right: r.right - bounds.left,
        bottom: r.bottom - bounds.top,
    }
}

fn try_patches(
    frame: &LayerFrame,
    current: impl Fn() -> bool,
    mut send: impl FnMut(RECT) -> bool,
) -> bool {
    let patches = frame.patches();
    // A call may synchronously replace the canvas. Don't touch the
    // original DC again after a failed call or a change of raster.
    !patches.is_empty()
        && patches
            .iter()
            .all(|&r| current() && send(source_rect(frame.bounds, r)))
}

impl Surface {
    pub(super) fn submit_layer(
        &self,
        frame: LayerFrame,
        incremental: bool,
        sample: Option<(Instant, u64)>,
    ) -> AppResult<()> {
        let r = frame.bounds;
        let dest = crate::live::layer_destination(
            self.hwnd,
            POINT {
                x: r.left,
                y: r.top,
            },
        )?;
        let size = SIZE {
            cx: r.right - r.left,
            cy: r.bottom - r.top,
        };
        let src = POINT::default();
        let blend = BLENDFUNCTION {
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let submit = sample.map(|_| Instant::now());
        let current = || self.state.borrow().canvas.matches(frame);
        let partial = incremental
            && try_patches(&frame, current, |dirty| unsafe {
                UpdateLayeredWindowIndirect(
                    self.hwnd,
                    &UPDATELAYEREDWINDOWINFO {
                        cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                        pptDst: &dest,
                        psize: &size,
                        hdcSrc: frame.dc,
                        pptSrc: &src,
                        pblend: &blend,
                        dwFlags: UPDATE_LAYERED_WINDOW_FLAGS(ULW_ALPHA.0 | ULW_EX_NORESIZE.0),
                        prcDirty: &dirty,
                        ..Default::default()
                    },
                )
                .as_bool()
            });
        // Never skip explicit invalidations without raster changes. Also
        // recover a resized HWND or a failed partial update in this paint.
        if !partial {
            if !current() {
                self.state.borrow_mut().canvas.invalidate_upload();
                return self.paint(None);
            }
            if let Err(e) = unsafe {
                UpdateLayeredWindow(
                    self.hwnd,
                    None,
                    Some(&dest),
                    Some(&size),
                    Some(frame.dc),
                    Some(&src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
            } {
                self.state.borrow_mut().canvas.invalidate_upload();
                return Err(error(e));
            }
        }
        if let (Some((started, generation)), Some(submit)) = (sample, submit)
            && current()
        {
            crate::check::perf::submitted(started, submit, generation, frame.dc);
        }
        if !self.state.borrow_mut().canvas.submitted(frame) {
            self.redraw();
        }
        Ok(())
    }
}

#[cfg(test)]
mod light_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        check,
        model::{Point, Rect, Screen},
        pixels::Dib,
    };

    #[test]
    fn unsubmitted_rasters_cover_old_and_new_pixels() -> AppResult<()> {
        check::menus::private(|| {
            let bounds = Rect {
                left: -480,
                top: -240,
                right: 160,
                bottom: 160,
            };
            let mut desktop = Desktop::new(vec![Screen {
                id: "left".into(),
                work: bounds,
                physical_dpi: 144,
                dpi: 144,
                line_px: 24,
                checkboxes: false,
                labels: Vec::new(),
            }])?;
            let mut images = Images::stock()?;
            let mut canvas = Canvas::new(bounds, Background::Transparent)?;
            canvas.draw(&desktop, &mut images, false)?;
            let initial = canvas.layer_frame();
            assert_eq!(initial.dirty, Some(bounds));
            assert!(canvas.submitted(initial));
            let mut retained = canvas.dib.pixels().to_vec();
            desktop.down(Point { x: -400, y: -180 }, Mods::default());
            desktop.move_to(Point { x: -210, y: -120 });
            canvas.draw(&desktop, &mut images, false)?;
            let earlier = canvas.layer_frame();
            desktop.move_to(Point { x: 24, y: 25 });
            canvas.draw(&desktop, &mut images, false)?;
            canvas.draw(&desktop, &mut images, false)?;
            let frame = canvas.layer_frame();
            assert_eq!(frame.patches(), frame.dirty.as_slice());
            let patch = source_rect(bounds, frame.dirty.expect("pending local damage"));
            let stride = canvas.dib.w as usize;
            let pixels = canvas.dib.pixels();
            for y in patch.top..patch.bottom {
                let row = y as usize * stride;
                let span = row + patch.left as usize..row + patch.right as usize;
                retained[span.clone()].copy_from_slice(&pixels[span]);
            }
            assert!(retained == pixels);
            assert!(!canvas.submitted(earlier));
            assert_eq!(canvas.layer_frame().dirty, Some(bounds));
            let same = canvas.layer_frame();
            canvas.draw(&desktop, &mut images, false)?;
            assert!(canvas.submitted(same));
            canvas.refresh_labels();
            canvas.draw(&desktop, &mut images, false)?;
            assert_eq!(canvas.layer_frame().dirty, Some(bounds));
            Ok(())
        })
    }

    #[test]
    fn print_does_not_consume_damage_and_resized_layer_recovers() -> AppResult<()> {
        check::menus::process::private_test(|| {
            let dir = crate::fixture::fresh_dir("sync-submission")?;
            let a = dir.join("primary");
            let b = dir.join("public");
            for path in [&a, &b] {
                std::fs::create_dir(path).map_err(|e| e.to_string())?;
            }
            let app = Window::check_layer(&a, &b)?;
            let layer = || app.state.borrow().canvas.layer_frame();
            let r = layer().bounds;
            assert_eq!(layer().dirty, None);
            unsafe {
                SetWindowPos(
                    app.hwnd,
                    None,
                    0,
                    0,
                    320,
                    270,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            }
            .map_err(error)?;
            let mut actual = RECT::default();
            unsafe { GetWindowRect(app.hwnd, &mut actual) }.map_err(error)?;
            assert_eq!(
                (actual.right - actual.left, actual.bottom - actual.top),
                (320, 270)
            );
            {
                let mut s = app.state.borrow_mut();
                let work = s.layout.monitors[0].work;
                let point = |n| Point {
                    x: work.left + n,
                    y: work.top + n,
                };
                s.desktop.down(point(10), Mods::default());
                s.desktop.move_to(point(80));
            }
            let print = Dib::new(128, 128)?;
            check::send_owned(app.hwnd, WM_PRINTCLIENT, print.dc.0 as usize, 0);
            app.check_error()?;
            assert_eq!(layer().patches().len(), 1);
            // The HWND has the wrong size. ULW_EX_NORESIZE must reject
            // this patch, and the same paint must restore full coverage.
            app.paint_frame(None, true)?;
            assert_eq!(layer().dirty, None);
            unsafe { GetWindowRect(app.hwnd, &mut actual) }.map_err(error)?;
            assert_eq!(
                (actual.left, actual.top, actual.right, actual.bottom),
                (r.left, r.top, r.right, r.bottom)
            );
            app.check_error()
        })
    }
}
