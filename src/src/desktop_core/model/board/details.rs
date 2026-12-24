//! One projection for the frozen name, scrolling metadata, header hit targets
//! and scrollbar. Horizontal travel never changes which rows are bound.
use super::*;
use geometry::{h, px, rect, w};

pub(super) fn heading(s: Style, dpi: u32) -> i32 {
    if s.layout == Layout::Details && !s.hide_heading {
        px(dpi, s.font_size + 18)
    } else {
        0
    }
}

pub struct Details {
    pub columns: [(Sort, Rect); 5],
    pub track: Rect,
    pub thumb: Rect,
    pub limit: i32,
    pub offset: i32,
}

impl Details {
    pub fn split(&self) -> i32 {
        self.columns[0].1.right
    }

    pub fn hit(&self, p: Point) -> Option<Part> {
        if self.limit > 0 && self.track.contains(p) {
            return Some(Part::Pan);
        }
        self.columns
            .iter()
            .find(|(_, r)| r.contains(p))
            .map(|&(sort, _)| Part::Column(sort))
    }

    pub(super) fn drag(&self, origin: Point, p: Point) -> i32 {
        let travel = (w(self.track) - w(self.thumb)).max(1);
        let x = if self.thumb.contains(origin) {
            self.thumb.left + p.x - origin.x
        } else {
            p.x - w(self.thumb) / 2
        };
        (i64::from((x - self.track.left).clamp(0, travel)) * i64::from(self.limit)
            / i64::from(travel)) as i32
    }
}

impl PanelFrame {
    pub fn details(&self) -> Option<Details> {
        if self.style.layout != Layout::Details || self.collapsed {
            return None;
        }
        let dp = |v| px(self.dpi, v);
        let r = self.content;
        let em = self.style.font_size;
        let fields = self.style.columns;
        let mut widths = [
            dp(10 * em + 20),
            dp(10 * em + 30),
            dp(4 * em + 26),
            dp(5 * em + 22),
        ];
        for (width, &(field, _)) in widths.iter_mut().zip(&crate::shelf::DETAIL_FIELDS[1..]) {
            if !fields.shows(field) {
                *width = 0;
            }
        }
        let total: i32 = widths.iter().sum();
        let width = w(r).max(0);
        let mut name = (width - total).max((width * 2 / 5).min(dp(11 * em + 30)));
        // Do not leave a sliver of the preceding field at the right stop.
        let mut suffix = 0;
        for col in widths.into_iter().rev() {
            suffix += col;
            let extra = width - name - suffix;
            if (0..dp(3 * em)).contains(&extra) {
                name += extra;
                break;
            }
        }
        let show_name = fields.shows(Sort::Name);
        if !show_name {
            name = dp((self.style.icon_size / 2).max(16) + 12).min(width / 2);
            let spare = (width - name - total).max(0);
            let count = widths.iter().filter(|&&w| w > 0).count() as i32;
            let mut i = 0;
            for field in &mut widths {
                if *field > 0 {
                    *field += spare * (i + 1) / count - spare * i / count;
                    i += 1;
                }
            }
        }
        let room = width - name;
        let limit = (total - room).max(0);
        let offset = self.pan.clamp(0, limit);
        let top = if self.style.hide_heading {
            r.top
        } else {
            self.grip.bottom.min(r.top)
        };
        let mut x = r.left;
        let mut col = |sort, width| {
            let bounds = rect(x, top, width, r.top - top);
            x += width;
            if sort == Sort::Name {
                x -= offset;
            }
            (sort, bounds)
        };
        let mut columns = [
            col(Sort::Name, name),
            col(Sort::Modified, widths[0]),
            col(Sort::Type, widths[1]),
            col(Sort::Extension, widths[2]),
            col(Sort::Size, widths[3]),
        ];
        if !show_name {
            columns[0].1.left = columns[0].1.right;
        }
        let track = rect(r.left + name, r.bottom, room, dp(12));
        let size = ((i64::from(room).pow(2) / i64::from(total.max(1))) as i32)
            .max(dp(24))
            .min(room);
        let left = track.left
            + (i64::from(room - size) * i64::from(offset) / i64::from(limit.max(1))) as i32;
        let thumb = rect(left, track.top, size, h(track));
        Some(Details {
            columns,
            track,
            thumb,
            limit,
            offset,
        })
    }
}

impl Board {
    pub fn pan_details(&mut self, p: Point, delta: i32) -> bool {
        let Some(hit) = self.hit(p) else { return false };
        let Some(f) = self.frames.iter().find(|f| f.id == hit.panel) else {
            return false;
        };
        let Some(table) = f.details() else {
            return false;
        };
        if !self.capturing() && table.limit != 0 {
            let distance = px(f.dpi, f.style.wheel_distance).max(1);
            let offset = (i64::from(table.offset) - i64::from(delta) * i64::from(distance) / 120)
                .clamp(0, i64::from(table.limit)) as i32;
            if offset != table.offset {
                self.pointer = Some(p);
                self.pans.insert(f.active, offset);
                self.refresh(false);
            }
        }
        true
    }
}
