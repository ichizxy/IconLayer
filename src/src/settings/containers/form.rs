//! One source of truth for tab order, native controls and DPI layout.
use super::*;
use frame::{EXTRA, STYLE};
use ui_core::Family;

pub(super) const SAVE: i32 = IDOK.0;
pub(super) const CANCEL: i32 = IDCANCEL.0;
pub(super) const RESET: i32 = 3;
pub(super) const QUICK: i32 = 4;
pub(super) const PAGE: i32 = 10;
pub(super) const NAME: i32 = 20;
pub(super) const MODE: i32 = 30;
pub(super) const LOCK: i32 = 40;
pub(super) const SCREEN: i32 = 41;
pub(super) const EDGE: i32 = 50;
pub(super) const WIDTH: i32 = 60;
pub(super) const HEIGHT: i32 = 61;
pub(super) const X: i32 = 62;
pub(super) const Y: i32 = 63;
pub(super) const THEME: i32 = 70;
pub(super) const MATERIAL: i32 = 80;
pub(super) const ALPHA: i32 = 90;
pub(super) const TINT: i32 = 100;
pub(super) const ACCENT: i32 = 110;
pub(super) const RADIUS: i32 = 120;
pub(super) const BORDER: i32 = 121;
pub(super) const HEADER: i32 = 130;
pub(super) const HEAD_SIZE: i32 = 140;
pub(super) const ICON: i32 = 141;
pub(super) const GAP: i32 = 142;
pub(super) const LABELS: i32 = 143;
pub(super) const FONT: i32 = 144;
pub(super) const ZOOM: i32 = 150;
pub(super) const DURATION: i32 = 151;
pub(super) const COLLAPSED: i32 = 152;
pub(super) const AUTO: i32 = 153;
pub(super) const DELAY: i32 = 154;
pub(super) const TRACK: i32 = 200;
pub(super) const LABEL: i32 = 400;
pub(super) const PAGES: [&str; 4] = ["布局", "外观", "标题与图标", "动效"];
pub(super) const MODES: [(Layout, &str); 3] = [
    (Layout::Grid, "网格"),
    (Layout::List, "列表"),
    (Layout::Dock, "Dock"),
];
pub(super) const EDGES: [(Edge, &str); 5] = [
    (Edge::Free, "自由"),
    (Edge::Top, "上"),
    (Edge::Bottom, "下"),
    (Edge::Left, "左"),
    (Edge::Right, "右"),
];
pub(super) const MATERIALS: [(Material, &str); 3] = [
    (Material::Glass, "玻璃"),
    (Material::Mist, "雾面"),
    (Material::Solid, "纯色"),
];
pub(super) const HEADERS: [(Header, &str); 4] = [
    (Header::Classic, "经典"),
    (Header::Pill, "胶囊"),
    (Header::Minimal, "极简"),
    (Header::None, "无"),
];
pub(super) const TINTS: [u32; 6] = [0xe9f2ff, 0xffffff, 0xe8f6f2, 0xf2eaff, 0xffe7dc, 0x242d3d];
pub(super) const ACCENTS: [u32; 6] = [0x326be8, 0x714bea, 0x098574, 0xd28123, 0xd3436a, 0x344357];
// Each choice group owns a contiguous Win32 ID range.
pub(super) const LAST_PAGE: i32 = PAGE + PAGES.len() as i32 - 1;
pub(super) const LAST_MODE: i32 = MODE + MODES.len() as i32 - 1;
pub(super) const LAST_EDGE: i32 = EDGE + EDGES.len() as i32 - 1;
pub(super) const DARK: i32 = THEME + 1;
pub(super) const LAST_MATERIAL: i32 = MATERIAL + MATERIALS.len() as i32 - 1;
pub(super) const LAST_HEADER: i32 = HEADER + HEADERS.len() as i32 - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Tab,
    Action,
    Text,
    Radio,
    Color(i32, u32),
    Switch,
    Edit,
    Number(i32, i32),
    Track(i32, i32),
    Screen,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Widget {
    pub id: i32,
    pub page: i32,
    pub label: &'static str,
    pub kind: Kind,
    pub area: RECT,
}

impl Widget {
    pub fn visible(self, page: i32) -> bool {
        self.page == 0 || self.page == page
    }

    pub fn enabled(self, p: &Panel, screens: usize) -> bool {
        let id = self.id % TRACK;
        let s = p.style;
        match id {
            SCREEN => !p.locked && screens > 1,
            MODE..=LAST_MODE => {
                !p.locked
                    || (MODES[(id - MODE) as usize].0 == Layout::Dock) == (s.layout == Layout::Dock)
            }
            EDGE..=LAST_EDGE => !p.locked && s.layout == Layout::Dock,
            WIDTH | HEIGHT => !p.locked,
            X => !p.locked && (s.layout != Layout::Dock || !s.edge.vertical()),
            Y => {
                !p.locked
                    && (s.layout != Layout::Dock || !matches!(s.edge, Edge::Top | Edge::Bottom))
            }
            HEAD_SIZE => s.header != Header::None,
            FONT => s.labels,
            DELAY => s.auto_collapse,
            _ => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Metrics {
    pub design: Design,
    pub dpi: i32,
    pub w: i32,
    pub h: i32,
}

struct Slot {
    title: RECT,
    control: RECT,
    readout: RECT,
}

pub(super) fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

impl Metrics {
    pub fn fit(design: Design, dpi: i32, width: i32, height: i32) -> Self {
        let dpi = dpi.min(width * 96 / 390).min(height * 96 / 390).max(1);
        let (max_w, max_h) = match design.family() {
            _ if theme::frosted(design) => (672, 516),
            Family::Island => (544, 530),
            Family::Deck => (632, 516),
            Family::Index => (636, 442),
        };
        Self {
            design,
            dpi,
            w: (width * 96 / dpi).min(max_w),
            h: (height * 96 / dpi).min(max_h),
        }
    }
    pub fn px(self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }
    pub fn scale(self, r: RECT) -> RECT {
        rect(
            self.px(r.left),
            self.px(r.top),
            self.px(r.right),
            self.px(r.bottom),
        )
    }
    pub fn tabs(self) -> i32 {
        frame::HEADER
            + if self.side() {
                0
            } else {
                (self.h / 9).clamp(40, 48)
            }
    }
    pub fn footer(self) -> i32 {
        self.h - (self.h / 8).clamp(48, 64)
    }
    pub fn margin(self) -> i32 {
        match self.design.family() {
            _ if self.side() => 14,
            Family::Island if self.w >= 455 => 24,
            Family::Deck if self.w >= 455 => 18,
            _ => 14,
        }
    }

    pub fn action_width(self) -> i32 {
        if self.w < 455 { 74 } else { 94 }
    }

    pub fn field_padding(self) -> i32 {
        if self.h < 468 || self.channels() {
            4
        } else {
            6
        }
    }

    pub fn side(self) -> bool {
        (theme::frosted(self.design) || self.design.family() == Family::Index) && self.w >= 560
    }

    pub fn rail(self) -> i32 {
        if self.side() { 152 } else { 0 }
    }

    pub fn channels(self) -> bool {
        self.design.family() == Family::Deck && self.w >= 600 && self.h >= 484
    }

    fn tab(self, n: i32) -> RECT {
        let m = self.margin();
        if self.side() {
            let y = frame::HEADER + 6 + 42 * n;
            rect(10, y, self.rail() - 10, y + 42)
        } else {
            let x = |i| m + (self.w - 2 * m) * i / 4;
            rect(x(n), frame::HEADER, x(n + 1), self.tabs())
        }
    }

    // The channel strip sits above its TRACKBAR. The edit and the fader
    // below it never span a neighbour's lane. Tab order is unchanged.
    pub fn channel(self, id: i32) -> RECT {
        let (row, rows, column, columns) = match id {
            NAME | MODE => (0, 4, i32::from(id == MODE), 2),
            LOCK | SCREEN => (1, 4, i32::from(id == SCREEN), 2),
            EDGE => (2, 4, 0, 1),
            WIDTH..=Y => (3, 4, id - WIDTH, 4),
            THEME | MATERIAL => (0, 4, i32::from(id == MATERIAL), 2),
            ALPHA => (1, 4, 0, 1),
            TINT | ACCENT => (2, 4, i32::from(id == ACCENT), 2),
            RADIUS | BORDER => (3, 4, id - RADIUS, 2),
            HEADER | HEAD_SIZE => (0, 3, i32::from(id == HEAD_SIZE), 2),
            ICON | GAP => (1, 3, id - ICON, 2),
            LABELS | FONT => (2, 3, id - LABELS, 2),
            ZOOM | DURATION => (0, 3, id - ZOOM, 2),
            COLLAPSED | AUTO => (1, 3, id - COLLAPSED, 2),
            DELAY => (2, 3, 0, 1),
            _ => unreachable!("not a channel"),
        };
        let x = |i| 6 + (self.w - 12) * i / columns;
        let y = |i| self.tabs() + (self.footer() - self.tabs()) * i / rows;
        rect(x(column), y(row), x(column + 1), y(row + 1))
    }

    // The bands used to draw each section also position its native children.
    // Split after layout type, color, title and hover animation respectively.
    pub fn sections(self, page: i32) -> [(RECT, i32); 2] {
        let (rows, split) = [(7, 2), (7, 5), (6, 2), (5, 2)][(page - PAGE) as usize];
        let gap = if self.h < 468 { 6 } else { 10 };
        let m = self.margin();
        let top = self.tabs() + gap;
        let end = self.footer() - gap;
        let mid = top + (end - top - gap) * split / rows;
        [
            (rect(self.rail() + m, top, self.w - m, mid), split),
            (
                rect(self.rail() + m, mid + gap, self.w - m, end),
                rows - split,
            ),
        ]
    }

    fn slot(self, page: i32, i: i32, id: i32, kind: Kind) -> Slot {
        let fader = matches!(kind, Kind::Number(..)) && !matches!(id, WIDTH..=Y);
        if self.channels() {
            let cell = self.channel(id);
            let (l, r) = (cell.left + 12, cell.right - 12);
            let cy = (cell.top + cell.bottom) / 2;
            return Slot {
                title: rect(l, cy - 31, if fader { r - 76 } else { r }, cy - 3),
                control: if kind == Kind::Switch {
                    rect(l - 8, cy - 20, r + 8, cy + 20)
                } else {
                    rect(l, cy, r, cy + 34)
                },
                readout: rect(r - 68, cy - 31, r, cy - 3),
            };
        }
        let [first, second] = self.sections(page);
        let ((section, count), i) = if i < first.1 {
            (first, i)
        } else {
            (second, i - first.1)
        };
        let pad = if self.h < 468 { 2 } else { 6 };
        let top = section.top + pad;
        let height = section.bottom - top - pad;
        let y = top + height * (2 * i + 1) / (2 * count);
        let half = (height / count / 2 - 2).clamp(13, 16);
        let band = |x, r| rect(x, y - half, r, y + half);
        let compact = self.w - self.rail() < 455;
        let inset = if compact { 8 } else { 14 };
        let m = section.left + inset;
        let end = section.right - inset;
        let input = m + if compact { 88 } else { 110 };
        let mid = (input + end) / 2;
        let (left, input, end) = match id {
            WIDTH | X => (m, input, mid - 34),
            HEIGHT | Y => (mid - 12, mid + 50, end),
            _ => (m, input, end),
        };
        Slot {
            title: band(left, input - 4),
            control: match kind {
                Kind::Switch => band(left - 8, end + 8),
                _ if fader => band(input, end - 82),
                _ => band(input, end),
            },
            readout: band(end - 68, end),
        }
    }

    pub fn widgets(self) -> Vec<Widget> {
        let mut widgets = vec![];
        let mut add = |page, id, label, kind, area| {
            widgets.push(Widget {
                page,
                id,
                label,
                kind,
                area: self.scale(area),
            })
        };
        for (i, label) in PAGES.iter().enumerate() {
            let n = i as i32;
            add(0, PAGE + n, *label, Kind::Tab, self.tab(n));
        }
        let mut row = |page: i32,
                       i: i32,
                       id: i32,
                       label: &'static str,
                       kind: Kind,
                       options: &[&'static str]| {
            let page = page + PAGE;
            let Slot {
                title,
                control,
                readout,
            } = self.slot(page, i, id, kind);
            if kind == Kind::Switch {
                add(page, id, label, kind, control);
                return;
            }
            add(page, id + LABEL, label, Kind::Text, title);
            let (start, right) = (control.left, control.right);
            let edit = |r: RECT| {
                let cy = (r.top + r.bottom) / 2;
                rect(r.left + 8, cy - 10, r.right - 8, cy + 10)
            };
            let segments = |index: i32, count: i32, until: i32| {
                let gap = if kind == Kind::Radio { 0 } else { 4 };
                let x = |n: i32| start + (until - start + gap) * n / count;
                rect(x(index), control.top, x(index + 1) - gap, control.bottom)
            };
            match kind {
                Kind::Radio => {
                    for (n, label) in options.iter().enumerate() {
                        add(
                            page,
                            id + n as i32,
                            label,
                            kind,
                            segments(n as i32, options.len() as i32, right),
                        );
                    }
                }
                Kind::Edit if matches!(id, TINT | ACCENT) => {
                    let (swatches, names) = if id == TINT {
                        (TINTS, ["冰蓝", "瓷白", "薄荷", "藤紫", "杏色", "石墨"])
                    } else {
                        (ACCENTS, ["蓝", "紫", "绿", "橙", "红", "灰"])
                    };
                    for (n, color) in swatches.into_iter().enumerate() {
                        add(
                            page,
                            id + n as i32 + 1,
                            names[n],
                            Kind::Color(id, color),
                            segments(n as i32, 6, right - 106),
                        );
                    }
                    add(
                        page,
                        id,
                        label,
                        kind,
                        edit(RECT {
                            left: right - 96,
                            ..control
                        }),
                    );
                }
                Kind::Number(lo, hi) if !matches!(id, WIDTH..=Y) => {
                    add(page, id + TRACK, label, Kind::Track(lo, hi), control);
                    add(page, id, label, kind, edit(readout));
                }
                Kind::Screen => add(page, id, label, kind, control),
                _ => add(page, id, label, kind, edit(control)),
            }
        };
        use Kind::*;
        row(0, 0, NAME, "标签页名称", Edit, &[]);
        row(0, 1, MODE, "排列方式", Radio, &MODES.map(|(_, name)| name));
        row(0, 2, LOCK, "锁定位置与大小", Switch, &[]);
        row(0, 3, SCREEN, "显示器", Screen, &[]);
        row(0, 4, EDGE, "Dock 贴边", Radio, &EDGES.map(|(_, name)| name));
        for (id, label) in [(WIDTH, "宽度"), (HEIGHT, "高度")] {
            row(0, 5, id, label, Number(1, 65535), &[]);
        }
        for (id, label) in [(X, "横坐标"), (Y, "纵坐标")] {
            row(0, 6, id, label, Number(-1_000_000, 1_000_000), &[]);
        }

        row(1, 0, THEME, "颜色模式", Radio, &["浅色", "深色"]);
        row(
            1,
            1,
            MATERIAL,
            "材质",
            Radio,
            &MATERIALS.map(|(_, name)| name),
        );
        row(1, 2, ALPHA, "透明度 %", Number(0, 100), &[]);
        row(1, 3, TINT, "底色", Edit, &[]);
        row(1, 4, ACCENT, "强调色", Edit, &[]);
        row(1, 5, RADIUS, "圆角", Number(0, 48), &[]);
        row(1, 6, BORDER, "描边", Number(0, 4), &[]);

        row(
            2,
            0,
            HEADER,
            "标题栏",
            Radio,
            &HEADERS.map(|(_, name)| name),
        );
        row(2, 1, HEAD_SIZE, "标题栏高度", Number(24, 64), &[]);
        row(2, 2, ICON, "图标尺寸", Number(16, 96), &[]);
        row(2, 3, GAP, "图标间距", Number(0, 32), &[]);
        row(2, 4, LABELS, "显示图标文字", Switch, &[]);
        row(2, 5, FONT, "文字大小", Number(9, 24), &[]);

        row(3, 0, ZOOM, "悬停放大 %", Number(0, 80), &[]);
        row(3, 1, DURATION, "时长 (毫秒)", Number(0, 600), &[]);
        row(3, 2, COLLAPSED, "折叠", Switch, &[]);
        row(3, 3, AUTO, "自动收起", Switch, &[]);
        row(3, 4, DELAY, "延迟 (毫秒)", Number(0, 5000), &[]);
        let margin = if self.side() { 26 } else { self.margin() };
        let y = (self.footer() + self.h) / 2;
        let end = self.w - margin;
        let width = self.action_width();
        let save = end - width * 2 - 10;
        for (id, label, x, r) in [
            (RESET, "恢复默认样式", margin, margin + 100),
            (QUICK, "快速样式", save - 48, save - 14),
            (SAVE, "确定", save, end - width - 10),
            (CANCEL, "取消", end - width, end),
        ] {
            add(0, id, label, Action, rect(x, y - 17, r, y + 17));
        }
        widgets
    }
}

pub(super) struct Position {
    pub scale: Metrics,
    pub window: RECT,
}

impl Position {
    pub fn monitor(design: Design, at: POINT, suggested: Option<(u32, RECT)>) -> AppResult<Self> {
        unsafe {
            let (dpi, monitor) = match suggested {
                Some((dpi, r)) => (dpi, MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST)),
                None => {
                    let m = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
                    let (mut dpi, mut y) = (0, 0);
                    GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut y).map_err(error)?;
                    (dpi, m)
                }
            };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok().map_err(error)?;
            Self::on(design, dpi, info.rcWork, at, suggested.map(|(_, r)| r))
        }
    }

    pub fn on(
        design: Design,
        dpi: u32,
        work: RECT,
        at: POINT,
        suggested: Option<RECT>,
    ) -> AppResult<Self> {
        let width = work.right - work.left;
        let height = work.bottom - work.top;
        let scale = Metrics::fit(design, dpi as i32, width, height);
        let w = scale.px(scale.w);
        let h = scale.px(scale.h);
        // Prefer a side clear of the point that opened the panel for live previews.
        let gap = scale.px(24);
        let (x, y) = suggested.map(|r| (r.left, r.top)).unwrap_or_else(|| {
            let x = if work.right - at.x >= at.x - work.left {
                at.x + gap
            } else {
                at.x - w - gap
            };
            (x, at.y - h / 2)
        });
        let x = x.clamp(work.left, (work.right - w).max(work.left));
        let y = y.clamp(work.top, (work.bottom - h).max(work.top));
        Ok(Self {
            scale,
            window: rect(x, y, x + w, y + h),
        })
    }

    pub fn create(&self, owner: HWND) -> AppResult<HWND> {
        unsafe {
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(None).map_err(error)?.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(error)?,
                lpszClassName: w!("RustIconLayer.ContainerSettings"),
                lpfnWndProc: Some(dialog_proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(error(windows::core::Error::from_thread()));
            }
            let r = self.window;
            CreateWindowExW(
                EXTRA,
                class.lpszClassName,
                w!("收纳盒设置"),
                STYLE,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                Some(owner),
                None,
                Some(class.hInstance),
                None,
            )
            .map_err(error)
        }
    }
}
