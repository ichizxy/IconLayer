use super::{
    Field, Form, Kind, Widget,
    ids::*,
    schema::{Input, PAGES, Row, swatches},
};
use ui_core::{Design, Interaction, Rect, Role};

const MIN_CLIENT: i32 = 390;
const COMPACT_WIDTH: i32 = 455;
const COMPACT_HEIGHT: i32 = 504;
const EDIT_INSET: i32 = 8;
const READOUT: i32 = 68;
const PREVIEW_HEIGHT: i32 = 156;
const PREVIEW_GAP: i32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub design: Design,
    pub dpi: i32,
    pub w: i32,
    pub h: i32,
    header: i32,
    side: bool,
}

#[derive(Clone, Copy)]
struct Dip {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

fn dip(left: i32, top: i32, right: i32, bottom: i32) -> Dip {
    Dip {
        left,
        top,
        right,
        bottom,
    }
}

impl Dip {
    fn edit(self) -> Self {
        let cy = (self.top + self.bottom) / 2;
        dip(
            self.left + EDIT_INSET,
            cy - 10,
            self.right - EDIT_INSET,
            cy + 10,
        )
    }

    fn segment(self, index: usize, count: usize, gap: i32) -> Self {
        let x = |i: usize| self.left + (self.right - self.left + gap) * i as i32 / count as i32;
        dip(x(index), self.top, x(index + 1) - gap, self.bottom)
    }
}

struct Slot {
    title: Dip,
    control: Dip,
    readout: Dip,
}

impl Metrics {
    /// Work area or actual client size in pixels, shared caption height in DIPs.
    pub fn fit(design: Design, dpi: i32, width: i32, height: i32, header: i32) -> Self {
        let dpi = dpi
            .min(width * 96 / MIN_CLIENT)
            .min(height * 96 / MIN_CLIENT)
            .max(1);
        let glass = design
            .resolve(Role::Settings, Interaction::default())
            .material
            .is_glass();
        let (max_w, max_h) = if glass { (672, 516) } else { (544, 530) };
        let w = (width * 96 / dpi).min(max_w);
        Self {
            design,
            dpi,
            w,
            h: (height * 96 / dpi).min(max_h + PREVIEW_HEIGHT + PREVIEW_GAP),
            header,
            side: glass && w >= 560,
        }
    }

    pub fn px(self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }

    fn scale(self, r: Dip) -> Rect {
        Rect {
            left: self.px(r.left),
            top: self.px(r.top),
            right: self.px(r.right),
            bottom: self.px(r.bottom),
        }
    }

    pub fn tabs(self) -> i32 {
        self.header
            + if self.side {
                0
            } else {
                (self.h / 9).clamp(40, 48)
            }
    }

    pub fn footer(self) -> i32 {
        self.h - (self.h / 8).clamp(48, 64)
    }

    pub fn side(self) -> bool {
        self.side
    }

    pub fn rail(self) -> i32 {
        if self.side { 152 } else { 0 }
    }

    fn margin(self) -> i32 {
        if !self.side && self.w >= COMPACT_WIDTH {
            24
        } else {
            14
        }
    }

    fn tab(self, n: i32) -> Dip {
        let m = self.margin();
        if self.side {
            let y = self.header + 6 + 42 * n;
            dip(10, y, self.rail() - 10, y + 42)
        } else {
            // Reserve the caption first; share spare space equally. In
            // particular 标题与图标 must fit even in a 390 DIP client.
            let captions = |i: i32| {
                PAGES[..i as usize]
                    .iter()
                    .map(|page| 16 * page.label.chars().count() as i32)
                    .sum::<i32>()
            };
            let count = PAGE_COUNT as i32;
            let spare = self.w - 2 * m - captions(count);
            let x = |i| m + captions(i) + spare * i / count;
            dip(x(n), self.header, x(n + 1), self.tabs())
        }
    }

    fn spacing(self) -> (i32, i32) {
        if self.h < COMPACT_HEIGHT {
            (6, 2)
        } else {
            (10, 6)
        }
    }

    /// Reserve the controls before allocating a sample. Less dense pages
    /// can keep it even when Layout needs the entire client height.
    fn sample(self, rows: i32) -> Option<Dip> {
        let top = self.tabs()
            + if self.h < COMPACT_HEIGHT {
                10
            } else {
                PREVIEW_GAP
            };
        // Three section gaps, two padded groups and room for the edit rings.
        let (gap, pad) = self.spacing();
        let row = if self.h < COMPACT_HEIGHT { 32 } else { 35 };
        let available = self.footer() - top - 3 * gap - 4 * pad - rows * row;
        let m = self.margin();
        (available >= 68).then(|| {
            dip(
                self.rail() + m,
                top,
                self.w - m,
                top + available.min(PREVIEW_HEIGHT),
            )
        })
    }

    fn sections(self, rows: i32, split: i32) -> [(Dip, i32); 2] {
        let (gap, _) = self.spacing();
        let m = self.margin();
        let top = self.sample(rows).map_or(self.tabs(), |r| r.bottom) + gap;
        let end = self.footer() - gap;
        let mid = top + (end - top - gap) * split / rows;
        [
            (dip(self.rail() + m, top, self.w - m, mid), split),
            (
                dip(self.rail() + m, mid + gap, self.w - m, end),
                rows - split,
            ),
        ]
    }

    fn slot(self, sections: [(Dip, i32); 2], row: &Row, column: usize, columns: usize) -> Slot {
        let [first, second] = sections;
        let ((section, count), i) = if row.line < first.1 {
            (first, row.line)
        } else {
            (second, row.line - first.1)
        };
        let (_, pad) = self.spacing();
        let top = section.top + pad;
        let height = section.bottom - top - pad;
        let y = top + height * (2 * i + 1) / (2 * count);
        let half = (height / count / 2 - 2).clamp(13, 16);
        let band = |x, r| dip(x, y - half, r, y + half);
        let compact = self.w - self.rail() < COMPACT_WIDTH;
        let inset = if compact { 8 } else { 14 };
        let m = section.left + inset;
        let end = section.right - inset;
        let input = m + match row.input {
            Input::Number(field) if !field.is_placement() => 112,
            _ if compact => 88,
            _ => 110,
        };
        let mid = (input + end) / 2;
        // Paired placement values retain a shorter label in the second column.
        let (left, input, end) = match (column, columns) {
            (0, 1) => (m, input, end),
            (0, 2) => (m, input, mid - 34),
            (1, 2) => (mid - 12, mid + 50, end),
            _ => unreachable!("a form line has one or two parameters"),
        };
        Slot {
            title: band(left, input - 4),
            control: match row.input {
                Input::Toggle(_) => band(left - 8, end + 8),
                Input::Number(field) if !field.is_placement() => band(input, end - READOUT - 14),
                _ => band(input, end),
            },
            readout: band(end - READOUT, end),
        }
    }

    pub fn project(self) -> Form {
        let margin = self.margin();
        let width = if self.w < COMPACT_WIDTH { 74 } else { 94 };
        let mut form = Form {
            widgets: Vec::new(),
            dividers: Vec::new(),
            samples: [None; PAGE_COUNT],
            title: self.scale(dip(24, 0, self.w - 52, self.header)),
            error: self.scale(dip(
                margin,
                self.footer(),
                self.w - margin - 2 * width - 16,
                self.h,
            )),
        };
        let mut add = |page, id, label, kind, bounds| {
            let area = self.scale(bounds);
            // The edit is an independently positioned child. Expand its
            // rounded physical edges, not the unrounded logical slot.
            let focus = if matches!(kind, Kind::Edit(_)) {
                let pad = self.px(if self.h < COMPACT_HEIGHT { 4 } else { 6 });
                let side = self.px(EDIT_INSET);
                Rect {
                    left: area.left - side,
                    top: area.top - pad,
                    right: area.right + side,
                    bottom: area.bottom + pad,
                }
            } else {
                area
            };
            form.widgets.push(Widget {
                page,
                id,
                label,
                kind,
                area,
                focus,
            });
        };
        for (i, page) in PAGES.iter().enumerate() {
            add(
                0,
                PAGE + i as i32,
                page.label,
                Kind::Tab,
                self.tab(i as i32),
            );
        }
        for (i, page) in PAGES.iter().enumerate() {
            let id = PAGE + i as i32;
            let last = page.rows.last().expect("a page has controls");
            let mut append = |row: &Row, slot| {
                row.expand(slot, |key, label, kind, r| add(id, key, label, kind, r))
            };
            let rows = last.line + 1;
            form.samples[i] = self.sample(rows).map(|r| self.scale(r));
            let sections = self.sections(rows, page.split);
            let [(first, _), (second, _)] = sections;
            let y = self.px((first.bottom + second.top) / 2);
            form.dividers.push((
                id,
                Rect {
                    left: self.px(first.left),
                    top: y,
                    right: self.px(first.right),
                    bottom: y + 1,
                },
            ));
            for line in page.rows.chunk_by(|a, b| a.line == b.line) {
                for (column, row) in line.iter().enumerate() {
                    append(row, self.slot(sections, row, column, line.len()));
                }
            }
        }
        let margin = if self.side { 26 } else { margin };
        let y = (self.footer() + self.h) / 2;
        let end = self.w - margin;
        let save = end - width * 2 - 10;
        for (id, label, kind, x, r) in [
            (RESET, "恢复默认样式", Kind::Reset, margin, margin + 100),
            (QUICK, "快速样式", Kind::Quick, save - 48, save - 14),
            (SAVE, "确定", Kind::Save, save, end - width - 10),
            (CANCEL, "取消", Kind::Cancel, end - width, end),
        ] {
            add(0, id, label, kind, dip(x, y - 17, r, y + 17));
        }
        form
    }
}

impl Row {
    fn expand(&self, slot: Slot, mut add: impl FnMut(i32, &'static str, Kind, Dip)) {
        let Slot {
            title,
            control,
            readout,
        } = slot;
        let (id, label) = (self.id, self.label);
        if !matches!(self.input, Input::Toggle(_)) {
            add(id + LABEL, label, Kind::Text { target: id }, title);
        }
        match self.input {
            Input::Toggle(choice) => add(id, label, Kind::Switch(choice), control),
            Input::Shape => {
                let adjust = control.segment(5, 6, 0);
                let choices = Dip {
                    right: adjust.left - 4,
                    ..control
                };
                for (n, text) in ["继承", "原始", "圆形", "圆角", "方形"]
                    .into_iter()
                    .enumerate()
                {
                    add(id + n as i32, text, Kind::Shape, choices.segment(n, 5, 0));
                }
                add(ADJUST, "调整", Kind::Adjust, adjust);
            }
            Input::Screen => add(id, label, Kind::Screen, control),
            Input::Name => add(id, label, Kind::Edit(Field::Name), control.edit()),
            Input::Options(options) => {
                let last = id + options.len() as i32 - 1;
                for (n, &(choice, name)) in options.iter().enumerate() {
                    let kind = Kind::Radio {
                        choice,
                        first: id,
                        last,
                    };
                    // Keep the original layout IDs. Both Dock labels
                    // need about twice the width of a short view name.
                    let area = if id == MODE {
                        let cuts = [0, 1, 2, 4, 6, 7, 8];
                        let a = control.segment(cuts[n], 8, 0);
                        Dip {
                            right: control.segment(cuts[n + 1] - 1, 8, 0).right,
                            ..a
                        }
                    } else {
                        control.segment(n, options.len(), 0)
                    };
                    add(id + n as i32, name, kind, area);
                }
            }
            Input::Color(field) => {
                let colors = swatches(field);
                let chips = Dip {
                    right: control.right - 106,
                    ..control
                };
                for (n, &(color, name)) in colors.iter().enumerate() {
                    let kind = Kind::Color {
                        field,
                        color,
                        edit: id,
                    };
                    add(
                        id + n as i32 + 1,
                        name,
                        kind,
                        chips.segment(n, colors.len(), 4),
                    );
                }
                let value = Dip {
                    left: control.right - 96,
                    ..control
                };
                add(id, label, Kind::Edit(Field::Color(field)), value.edit());
            }
            Input::Number(field) => {
                let value = if field.is_placement() {
                    control
                } else {
                    add(id + TRACK, label, Kind::Track { field, edit: id }, control);
                    readout
                };
                add(id, label, Kind::Edit(Field::Number(field)), value.edit());
            }
        }
    }
}
