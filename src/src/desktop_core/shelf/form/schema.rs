//! Declaration order is also keyboard order. Each row names its normal
//! line and its Deck lane; consecutive parameters with the same index
//! share the available width. No second list of controls for wide layouts.
use super::{Choice, ColorField, NumberField};
use crate::shelf::{Edge, Header, Layout, Material};

/// Stable identities shared by native controls, keyboard and animation.
/// Option groups use consecutive IDs beginning at their parameter's ID.
pub mod ids {
    pub const SAVE: i32 = 1;
    pub const CANCEL: i32 = 2;
    pub const RESET: i32 = 3;
    pub const QUICK: i32 = 4;
    pub const PAGE: i32 = 10;
    pub const APPEARANCE: i32 = PAGE + 1;
    pub const PAGE_COUNT: usize = super::PAGES.len();
    pub const LAST_PAGE: i32 = PAGE + PAGE_COUNT as i32 - 1;
    pub const NAME: i32 = 20;
    pub const MODE: i32 = 30;
    pub const LOCK: i32 = 40;
    pub const SCREEN: i32 = 41;
    pub const EDGE: i32 = 50;
    pub const WIDTH: i32 = 60;
    pub const HEIGHT: i32 = 61;
    pub const X: i32 = 62;
    pub const Y: i32 = 63;
    pub const THEME: i32 = 70;
    pub const MATERIAL: i32 = 80;
    pub const ALPHA: i32 = 90;
    pub const TINT: i32 = 100;
    pub const ACCENT: i32 = 110;
    pub const RADIUS: i32 = 120;
    pub const BORDER: i32 = 121;
    pub const HEADER: i32 = 130;
    pub const HEAD_SIZE: i32 = 140;
    pub const ICON: i32 = 141;
    pub const GAP: i32 = 142;
    pub const LABELS: i32 = 143;
    pub const FONT: i32 = 144;
    pub const ZOOM: i32 = 150;
    pub const DURATION: i32 = 151;
    pub const COLLAPSED: i32 = 152;
    pub const AUTO: i32 = 153;
    pub const DELAY: i32 = 154;
    pub const TRACK: i32 = 200;
    pub const ALPHA_TRACK: i32 = ALPHA + TRACK;
    pub const LABEL: i32 = 400;
}
use ids::*;

#[derive(Clone, Copy)]
pub(super) enum Input {
    Name,
    Options(&'static [(Choice, &'static str)]),
    Toggle(Choice),
    Screen,
    Number(NumberField),
    Color(ColorField),
}

pub(super) struct Row {
    pub line: i32,
    pub lane: i32,
    pub id: i32,
    pub label: &'static str,
    pub input: Input,
}

const fn row(line: i32, lane: i32, id: i32, label: &'static str, input: Input) -> Row {
    Row {
        line,
        lane,
        id,
        label,
        input,
    }
}

pub(super) struct Page {
    pub label: &'static str,
    pub split: i32,
    pub rows: &'static [Row],
}

const MODES: Input = Input::Options(&[
    (Choice::Layout(Layout::Grid), "网格"),
    (Choice::Layout(Layout::List), "列表"),
    (Choice::Layout(Layout::Dock), "Dock"),
]);
const EDGES: Input = Input::Options(&[
    (Choice::Edge(Edge::Free), "自由"),
    (Choice::Edge(Edge::Top), "上"),
    (Choice::Edge(Edge::Bottom), "下"),
    (Choice::Edge(Edge::Left), "左"),
    (Choice::Edge(Edge::Right), "右"),
]);
const THEMES: Input =
    Input::Options(&[(Choice::Dark(false), "浅色"), (Choice::Dark(true), "深色")]);
const MATERIALS: Input = Input::Options(&[
    (Choice::Material(Material::Glass), "玻璃"),
    (Choice::Material(Material::Mist), "雾面"),
    (Choice::Material(Material::Solid), "纯色"),
]);
const HEADERS: Input = Input::Options(&[
    (Choice::Header(Header::Classic), "经典"),
    (Choice::Header(Header::Pill), "胶囊"),
    (Choice::Header(Header::Minimal), "极简"),
    (Choice::Header(Header::None), "无"),
]);

use Input::*;
pub(super) const PAGES: &[Page] = &[
    Page {
        label: "布局",
        split: 2,
        rows: &[
            row(0, 0, NAME, "标签页名称", Name),
            row(1, 0, MODE, "排列方式", MODES),
            row(2, 1, LOCK, "锁定位置与大小", Toggle(Choice::Lock)),
            row(3, 1, SCREEN, "显示器", Screen),
            row(4, 2, EDGE, "Dock 贴边", EDGES),
            row(5, 3, WIDTH, "宽度", Number(NumberField::Width)),
            row(5, 3, HEIGHT, "高度", Number(NumberField::Height)),
            row(6, 3, X, "横坐标", Number(NumberField::X)),
            row(6, 3, Y, "纵坐标", Number(NumberField::Y)),
        ],
    },
    Page {
        label: "外观",
        split: 5,
        rows: &[
            row(0, 0, THEME, "颜色模式", THEMES),
            row(1, 0, MATERIAL, "材质", MATERIALS),
            row(2, 1, ALPHA, "透明度 %", Number(NumberField::Transparency)),
            row(3, 2, TINT, "底色", Color(ColorField::Tint)),
            row(4, 2, ACCENT, "强调色", Color(ColorField::Accent)),
            row(5, 3, RADIUS, "圆角", Number(NumberField::Radius)),
            row(6, 3, BORDER, "描边", Number(NumberField::Border)),
        ],
    },
    Page {
        label: "标题与图标",
        split: 2,
        rows: &[
            row(0, 0, HEADER, "标题栏", HEADERS),
            row(
                1,
                0,
                HEAD_SIZE,
                "标题栏高度",
                Number(NumberField::HeaderHeight),
            ),
            row(2, 1, ICON, "图标尺寸", Number(NumberField::IconSize)),
            row(3, 1, GAP, "图标间距", Number(NumberField::Gap)),
            row(4, 2, LABELS, "显示图标文字", Toggle(Choice::Labels)),
            row(5, 2, FONT, "文字大小", Number(NumberField::FontSize)),
        ],
    },
    Page {
        label: "动效",
        split: 2,
        rows: &[
            row(0, 0, ZOOM, "悬停放大 %", Number(NumberField::Zoom)),
            row(
                1,
                0,
                DURATION,
                "时长 (毫秒)",
                Number(NumberField::DurationMs),
            ),
            row(2, 1, COLLAPSED, "折叠", Toggle(Choice::Collapse)),
            row(3, 1, AUTO, "自动收起", Toggle(Choice::AutoCollapse)),
            row(4, 2, DELAY, "延迟 (毫秒)", Number(NumberField::DelayMs)),
        ],
    },
];

pub(super) fn swatches(field: ColorField) -> &'static [(u32, &'static str)] {
    match field {
        ColorField::Tint => &[
            (0xe9f2ff, "冰蓝"),
            (0xffffff, "瓷白"),
            (0xe8f6f2, "薄荷"),
            (0xf2eaff, "藤紫"),
            (0xffe7dc, "杏色"),
            (0x242d3d, "石墨"),
        ],
        ColorField::Accent => &[
            (0x326be8, "蓝"),
            (0x714bea, "紫"),
            (0x098574, "绿"),
            (0xd28123, "橙"),
            (0xd3436a, "红"),
            (0x344357, "灰"),
        ],
    }
}
