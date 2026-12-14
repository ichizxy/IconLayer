//! One source of truth for tab order, native controls and DPI layout.
use super::*;

pub(super) const SAVE: i32 = IDOK.0;
pub(super) const CANCEL: i32 = IDCANCEL.0;
pub(super) const RESET: i32 = 3;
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
    pub dpi: i32,
    pub w: i32,
    pub h: i32,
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
    pub fn fit(dpi: i32, width: i32, height: i32) -> Self {
        let dpi = dpi.min(width * 96 / 390).min(height * 96 / 348).max(1);
        Self {
            dpi,
            w: (width * 96 / dpi).min(512),
            h: (height * 96 / dpi).min(486),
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
        (self.h / 9).clamp(40, 54)
    }
    pub fn footer(self) -> i32 {
        self.h - (self.h / 8).clamp(48, 66)
    }
    pub fn margin(self) -> i32 {
        if self.w < 455 { 14 } else { 24 }
    }

    pub fn widgets(self) -> Vec<Widget> {
        let m = self.margin();
        let end = self.w - m;
        let input = m + if self.w < 450 { 92 } else { 110 };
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
            let x = |n: i32| m + (end - m) * n / 4;
            let n = i as i32;
            add(
                0,
                PAGE + n,
                *label,
                Kind::Tab,
                rect(x(n), 0, x(n + 1), self.tabs()),
            );
        }
        let mut row = |page: i32,
                       i: i32,
                       id: i32,
                       label: &'static str,
                       kind: Kind,
                       options: &[&'static str]| {
            let page = page + PAGE;
            let top = self.tabs() + 6;
            let height = self.footer() - top - 6;
            let count = [7, 7, 6, 5][(page - PAGE) as usize];
            let y = top + height * (2 * i + 1) / (2 * count);
            let half = (height / count / 2 - 3).clamp(13, 17);
            let band = |x, r| rect(x, y - half, r, y + half);
            if kind == Kind::Switch {
                add(page, id, label, kind, band(m, end));
                return;
            }
            let pair = matches!(id, WIDTH..=Y);
            let mid = (input + end) / 2;
            let (left, start, right) = match id {
                WIDTH | X => (m, input, mid - 34),
                HEIGHT | Y => (mid - 12, mid + 50, end),
                _ => (m, input, end),
            };
            add(page, id + LABEL, label, Kind::Text, band(left, start - 4));
            let edit = |x| rect(x + 6, y - 10, right - 6, y + 10);
            let segments = |index: i32, count: i32, until: i32| {
                let gap = 4;
                let x = |n: i32| start + (until - start + gap) * n / count;
                band(x(index), x(index + 1) - gap)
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
                    add(page, id, label, kind, edit(right - 96));
                }
                Kind::Number(lo, hi) if !pair => {
                    add(
                        page,
                        id + TRACK,
                        label,
                        Kind::Track(lo, hi),
                        band(start, right - 82),
                    );
                    add(page, id, label, kind, edit(right - 68));
                }
                Kind::Screen => add(page, id, label, kind, band(start, right)),
                _ => add(page, id, label, kind, edit(start)),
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

        row(1, 0, THEME, "主题", Radio, &["浅色", "深色"]);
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
        let y = (self.footer() + self.h) / 2;
        for (id, label, x, r) in [
            (RESET, "恢复默认样式", m - 4, m + 100),
            (CANCEL, "取消", end - 180, end - 96),
            (SAVE, "确定", end - 84, end),
        ] {
            add(0, id, label, Action, rect(x, y - 17, r, y + 17));
        }
        widgets
    }
}

const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_CLIPCHILDREN.0);
const EXTRA: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_APPWINDOW.0 | WS_EX_DLGMODALFRAME.0);

pub(super) struct Position {
    pub scale: Metrics,
    pub window: RECT,
}

impl Position {
    pub fn monitor(at: POINT, suggested: Option<(u32, RECT)>) -> AppResult<Self> {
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
            Self::on(dpi, info.rcWork, at, suggested.map(|(_, r)| r))
        }
    }

    pub fn on(dpi: u32, work: RECT, at: POINT, suggested: Option<RECT>) -> AppResult<Self> {
        let mut frame = RECT::default();
        unsafe { AdjustWindowRectExForDpi(&mut frame, STYLE, false, EXTRA, dpi) }.map_err(error)?;
        let width = work.right - work.left - (frame.right - frame.left);
        let height = work.bottom - work.top - (frame.bottom - frame.top);
        let scale = Metrics::fit(dpi as i32, width, height);
        let w = scale.px(scale.w) + frame.right - frame.left;
        let h = scale.px(scale.h) + frame.bottom - frame.top;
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
