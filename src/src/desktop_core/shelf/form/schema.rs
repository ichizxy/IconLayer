//! Declaration order is also keyboard order. Each row names its normal
//! line; consecutive parameters with the same index
//! share the available width. No second list of controls for wide layouts.
use super::{Choice, ColorField, NumberField};
use crate::shelf::{
    Edge, Header, Material,
    edit::{ARRANGEMENTS, LabelMode},
};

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
    pub const SIZING: i32 = 35;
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
    pub const FONT: i32 = 144;
    pub const LABELS: i32 = 145;
    pub const ZOOM: i32 = 150;
    pub const DURATION: i32 = 151;
    pub const COLLAPSED: i32 = 152;
    pub const AUTO: i32 = 153;
    pub const DELAY: i32 = 154;
    pub const LENS_RADIUS: i32 = 155;
    pub const LENS_LIFT: i32 = 156;
    pub const WHEEL: i32 = 157;
    pub const SCROLL: i32 = 158;
    pub const EDGE_SPEED: i32 = 159;
    pub const HOVER: i32 = 160;
    pub const ADJUST: i32 = 175;
    pub const ICON_SHAPE: i32 = 170;
    pub const TRACK: i32 = 200;
    pub const ALPHA_TRACK: i32 = ALPHA + TRACK;
    pub const LABEL: i32 = 400;
}
use ids::*;

#[derive(Clone, Copy)]
pub(super) enum Input {
    Shape,
    Name,
    Options(&'static [(Choice, &'static str)]),
    Toggle(Choice),
    Screen,
    Number(NumberField),
    Color(ColorField),
}

pub(super) struct Row {
    pub line: i32,
    pub id: i32,
    pub label: &'static str,
    pub input: Input,
}

const fn row(line: i32, id: i32, label: &'static str, input: Input) -> Row {
    Row {
        line,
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

const SIZES: Input = Input::Options(&[
    (Choice::FitContent(false), "固定尺寸"),
    (Choice::FitContent(true), "适应内容"),
]);
const LABEL_MODES: Input = Input::Options(&[
    (Choice::Labels(LabelMode::Always), "常显"),
    (Choice::Labels(LabelMode::Hover), "悬停显示"),
    (Choice::Labels(LabelMode::Hidden), "隐藏"),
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
        split: 3,
        rows: &[
            row(0, NAME, "标签页名称", Name),
            row(1, MODE, "排列", Options(ARRANGEMENTS)),
            row(2, SIZING, "尺寸", SIZES),
            row(3, LOCK, "锁定位置与大小", Toggle(Choice::Lock)),
            row(4, SCREEN, "显示器", Screen),
            row(5, EDGE, "Dock 贴边", EDGES),
            row(6, WIDTH, "宽度", Number(NumberField::Width)),
            row(6, HEIGHT, "高度", Number(NumberField::Height)),
            row(7, X, "横坐标", Number(NumberField::X)),
            row(7, Y, "纵坐标", Number(NumberField::Y)),
        ],
    },
    Page {
        label: "外观",
        split: 5,
        rows: &[
            row(0, THEME, "颜色模式", THEMES),
            row(1, MATERIAL, "材质", MATERIALS),
            row(2, ALPHA, "透明度 %", Number(NumberField::Transparency)),
            row(3, TINT, "底色", Color(ColorField::Tint)),
            row(4, ACCENT, "强调色", Color(ColorField::Accent)),
            row(5, RADIUS, "圆角 DIP", Number(NumberField::Radius)),
            row(6, BORDER, "描边 DIP", Number(NumberField::Border)),
        ],
    },
    Page {
        label: "标题与图标",
        split: 2,
        rows: &[
            row(0, HEADER, "标题栏", HEADERS),
            row(
                1,
                HEAD_SIZE,
                "标题高度 DIP",
                Number(NumberField::HeaderHeight),
            ),
            row(2, ICON, "图标尺寸 DIP", Number(NumberField::IconSize)),
            row(3, GAP, "图标间距 DIP", Number(NumberField::Gap)),
            row(4, LABELS, "图标名称", LABEL_MODES),
            row(5, FONT, "文字大小 DIP", Number(NumberField::FontSize)),
            row(6, ICON_SHAPE, "图标形状", Input::Shape),
        ],
    },
    Page {
        label: "动效",
        split: 3,
        rows: &[
            row(0, ZOOM, "悬停放大 %", Number(NumberField::Zoom)),
            row(
                1,
                LENS_RADIUS,
                "放大半径 DIP",
                Number(NumberField::LensRadius),
            ),
            row(2, LENS_LIFT, "抬升高度 DIP", Number(NumberField::LensLift)),
            row(3, HOVER, "悬停时长 ms", Number(NumberField::HoverMs)),
            row(4, DURATION, "过渡时长 ms", Number(NumberField::DurationMs)),
        ],
    },
    Page {
        label: "行为",
        split: 3,
        rows: &[
            row(0, WHEEL, "滚轮步长 DIP", Number(NumberField::WheelDistance)),
            row(1, SCROLL, "滚动时长 ms", Number(NumberField::ScrollMs)),
            row(
                2,
                EDGE_SPEED,
                "边缘滚动 行/秒",
                Number(NumberField::EdgeSpeed),
            ),
            row(3, COLLAPSED, "折叠", Toggle(Choice::Collapse)),
            row(4, AUTO, "自动收起", Toggle(Choice::AutoCollapse)),
            row(5, DELAY, "收起延迟 ms", Number(NumberField::DelayMs)),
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
