//! Folder controls use the panel ink, font, clipping and damage tracking.
use super::*;
use crate::model::LayoutItem;

pub(crate) struct DirectoryView {
    pub frame: PanelFrame,
    pub navigation: Navigation,
    pub cells: HashMap<usize, FileCell>,
}

pub(crate) struct FileCell {
    pub frame: Frame,
    pub item: LayoutItem,
    pub size: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Link {
    Back,
    Forward,
    Up,
    Home,
    Ancestor(usize),
    Retry,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Button {
    pub bounds: Rect,
    pub link: Link,
    pub title: String,
    pub enabled: bool,
    pub hot: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Navigation {
    pub buttons: Vec<Button>,
    pub message: String,
    pub hover: String,
    pub band: Option<Rect>,
}

impl Navigation {
    pub(super) fn paint(
        &self,
        out: &mut Paint<'_>,
        text: &mut typography::Cache,
        f: &PanelFrame,
        c: Palette,
    ) -> AppResult<()> {
        let d = |n| dp(f.dpi, n);
        let bar = f.file_bar();
        if h(bar) > 0 {
            for b in &self.buttons {
                let r = b.bounds;
                if b.enabled && b.hot {
                    round(out, inset(r, d(2)), d(5), fade(c.ink, 32));
                }
                let ink = if !b.enabled {
                    fade(c.ink, 85)
                } else if b.hot {
                    c.accent
                } else {
                    c.ink
                };
                if matches!(b.link, Link::Ancestor(_) | Link::Retry) {
                    let mut ty = Type::new(d(12), Some(ink));
                    ty.center = 0;
                    ty.strong = b.link == Link::Retry;
                    ty.tail = true;
                    if w(r) > d(6) {
                        text.draw(out, inset(r, d(2)), &b.title, ty)?;
                    }
                    continue;
                }
                let scale = (f.dpi as f32 / 96.)
                    .min(w(r) as f32 / 16.)
                    .min(h(r) as f32 / 16.);
                let point = |x: f32, y: f32| {
                    (
                        (r.left + r.right) as f32 * 0.5 + x * scale,
                        (r.top + r.bottom) as f32 * 0.5 + y * scale,
                    )
                };
                let mut line =
                    |a, b, c, d| chrome::stroke(out, point(a, b), point(c, d), 1.35 * scale, ink);
                match b.link {
                    Link::Home => {
                        line(-6., 0., 0., -5.);
                        line(0., -5., 6., 0.);
                        line(-4., -1., -4., 5.);
                        line(4., -1., 4., 5.);
                        line(-4., 5., 4., 5.);
                        line(0., 5., 0., 2.);
                    }
                    Link::Up => {
                        line(0., 5., 0., -5.);
                        line(-4., -1., 0., -5.);
                        line(4., -1., 0., -5.);
                    }
                    _ => {
                        let sign = if b.link == Link::Back { -1. } else { 1. };
                        line(-5., 0., 5., 0.);
                        line(5. * sign, 0., sign, -4.);
                        line(5. * sign, 0., sign, 4.);
                    }
                }
            }
            round(
                out,
                rect(bar.left, bar.bottom - 1, w(bar), 1),
                0,
                fade(c.ink, 38),
            );
        }
        if !self.message.is_empty() {
            text.draw(
                out,
                f.content,
                &self.message,
                Type::new(d(12), Some(c.secondary)),
            )?;
        }
        Ok(())
    }
}
