use super::*;
#[cfg(test)]
mod checks;
use crate::domain::background::ImageFit;
/// Image sampling uses the same clipped visible spans as the box and never
/// creates additional hit-test areas. Letterbox pixels retain the body fill.
pub(super) fn draw(surface: &mut Surface, app: &BoxSession, view: &BoxView) {
    let Some(settings) = &app.appearance.background else {
        return;
    };
    let Some(image) = &app.background_image else {
        return;
    };
    let w = surface.width;
    let h = surface.height;
    let top = if view.has_title(app) {
        view.px(40).min(h)
    } else {
        0
    };
    let bottom = if view.has_status(app) {
        (h - view.px(30)).max(top)
    } else {
        h
    };
    if app.layout.collapsed || bottom <= top {
        return;
    }
    let iw = i64::from(image.width);
    let ih = i64::from(image.height);
    if iw == 0 || ih == 0 || image.pixels.len() as i64 != iw * ih {
        return;
    }
    let (rw, rh) = (i64::from(w), i64::from(bottom - top));
    let (dw, dh) = match settings.fit {
        ImageFit::Stretch => (rw, rh),
        ImageFit::Cover | ImageFit::Contain => {
            let wide = rw * ih > rh * iw;
            if wide == (settings.fit == ImageFit::Cover) {
                (rw, (ih * rw / iw).max(1))
            } else {
                ((iw * rh / ih).max(1), rh)
            }
        }
    };
    let (ox, oy) = ((rw - dw) / 2, (rh - dh) / 2);
    let alpha = (u32::from(settings.opacity) * u32::from(app.layout.opacity) + 127) / 255;
    let pixels = surface.pixels();
    for y in top..bottom {
        let sy = i64::from(y - top) - oy;
        if sy < 0 || sy >= dh {
            continue;
        }
        if let Some((left, right)) = view.visible_span(app, y) {
            for x in left..right {
                let sx = i64::from(x) - ox;
                if sx < 0 || sx >= dw {
                    continue;
                }
                let source = image.pixels[(sy * ih / dh * iw + sx * iw / dw) as usize];
                let a = (source >> 24) * alpha / 255;
                let dest = &mut pixels[(y * w + x) as usize];
                let blend = |shift: u32| {
                    (((source >> shift) & 255u32) * alpha / 255)
                        + (((*dest >> shift) & 255u32) * (255 - a) / 255)
                };
                *dest = ((a + (*dest >> 24) * (255 - a) / 255) << 24)
                    | (blend(16) << 16)
                    | (blend(8) << 8)
                    | blend(0);
            }
        }
    }
}
