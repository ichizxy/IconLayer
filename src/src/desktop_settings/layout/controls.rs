//! Global settings control identities, labels and keyboard order.
use crate::{Design, IconSize, LabelStyle, Theme};

// Stable control IDs; keep each radio group contiguous in both ID and tab order.
pub const ARCHIVES: i32 = 13;
pub const HISTORY: i32 = 110;
pub const STATUS: i32 = 111;
pub const CREATE_ARCHIVE: i32 = 112;
pub const LOAD_ARCHIVE: i32 = 113;
pub const CONFIRM_LOAD: i32 = 114;
pub const DELETE_ARCHIVE: i32 = 115;
pub const CONFIRM_DELETE: i32 = 116;
pub const OPEN_ARCHIVE_FOLDER: i32 = 117;
pub const GRID_SYSTEM: i32 = 120;
pub const GRID_COMPACT: i32 = 121;
pub const GRID_STANDARD: i32 = 122;
pub const GRID_LOOSE: i32 = 123;
pub const GRID_CUSTOM: i32 = 124;
pub const GRID_WIDTH: i32 = 125;
pub const GRID_HEIGHT: i32 = 126;
pub const GRID_PRESETS: [(u16, u16); 3] = [(72, 84), (80, 96), (96, 112)];

pub fn grid_choice(spacing: Option<(u16, u16)>) -> i32 {
    match spacing {
        None => GRID_SYSTEM,
        Some(pair) => GRID_PRESETS
            .iter()
            .position(|&p| p == pair)
            .map_or(GRID_CUSTOM, |i| GRID_COMPACT + i as i32),
    }
}
pub const SAVE: i32 = 1;
pub const CANCEL: i32 = 2;
pub const APPEAR: i32 = 10;
pub const THEME: i32 = 11;
pub const MENUS: i32 = 12;
pub const FIRST_THEME: i32 = 20;
pub const LAST_THEME: i32 = FIRST_THEME + Theme::ALL.len() as i32 - 1;
const _: () = assert!(LAST_THEME < SYSTEM);
pub const DEFAULT_THEME: i32 = FIRST_THEME + Theme::Default as i32;
pub const NATIVE: i32 = FIRST_THEME + Theme::Native as i32;
pub const SYSTEM: i32 = 30;
pub const LARGE: i32 = SYSTEM + SIZES.len() as i32 - 1;
const _: () = assert!(LARGE < PLAIN);
pub const PLAIN: i32 = 35;
pub const DARK: i32 = PLAIN + LABELS.len() as i32 - 1;
const _: () = assert!(DARK < BADGES);
pub const BADGES: i32 = 40;
pub const CHECKS: i32 = 41;
pub const SHOW_LABELS: i32 = 42;
pub const FAMILY: i32 = 43;
pub const POINTS: i32 = 44;
pub const FAMILY_TITLE: i32 = 45;
pub const POINTS_TITLE: i32 = 46;
pub const PLATE_TITLE: i32 = 47;
pub const WALLPAPER_BLUR: i32 = 48;
pub const SCOPE: i32 = 50;
pub const SEARCH: i32 = 51;
pub const RESET: i32 = 52;
pub const TREE: i32 = 53;
pub const NOTICE: i32 = 54;
pub const RESTORE: i32 = 55;
pub const ADD_ITEM: i32 = 56;
pub const GROUP: i32 = 57;
pub const MOVE: i32 = 58;
pub const MORE: i32 = 59;
pub const RENDERER_TITLE: i32 = 60;
pub const WINDOWS_MENU: i32 = 61;
pub const CUSTOM_MENU: i32 = 62;
pub const ORGANIZE: i32 = 63;
pub const DESKTOP_SUBMENU: i32 = 64;
pub const ADJUST: i32 = 106;
pub const ICONS: i32 = 80;
pub const ICON_SCOPE: i32 = 81;
pub const ICON_RESET: i32 = 82;
pub const SHAPE: i32 = 83;
pub const SHAPE_END: i32 = 86;
pub const PLATE: i32 = 87;
pub const HOVER: i32 = 91;
pub const SELECTED: i32 = 95;
pub const CHECK_SHAPE: i32 = 99;
pub const FOLLOW: i32 = 102;
pub const PICK: i32 = 103;
pub const OPACITY: i32 = 104;
pub const RADIUS: i32 = 105;
pub const STYLE_GROUPS: [(i32, i32, &str); 6] = [
    (SHAPE, SHAPE_END, "图标形状"),
    (PLATE, HOVER - 1, "图标底板"),
    (HOVER, SELECTED - 1, "悬停样式"),
    (SELECTED, CHECK_SHAPE - 1, "选中样式"),
    (CHECK_SHAPE, FOLLOW - 1, "复选框"),
    (FOLLOW, PICK, "强调色"),
];
pub const DAY: i32 = 70;
pub const NIGHT: i32 = 71;
pub const SIZES: [(Option<IconSize>, &str); 4] = [
    (None, "跟随系统"),
    (Some(IconSize::Small), "小"),
    (Some(IconSize::Medium), "中"),
    (Some(IconSize::Large), "大"),
];
pub const LABELS: [(LabelStyle, &str); 3] = [
    (LabelStyle::Native, "原生"),
    (LabelStyle::Light, "浅底"),
    (LabelStyle::Dark, "深底"),
];

pub fn label(id: i32) -> &'static str {
    match id {
        APPEAR => "外观",
        THEME => "主题",
        MENUS => "右键菜单",
        ARCHIVES => "桌面存档",
        HISTORY => "存档列表",
        CREATE_ARCHIVE => "手动存档",
        LOAD_ARCHIVE => "加载存档",
        CONFIRM_LOAD => "确认加载",
        DELETE_ARCHIVE => "删除",
        CONFIRM_DELETE => "确认删除",
        OPEN_ARCHIVE_FOLDER => "打开存档位置",
        NATIVE => "Windows 风格",
        FIRST_THEME..=LAST_THEME => Theme::ALL[(id - FIRST_THEME) as usize].label(),
        DAY => "白天",
        NIGHT => "黑夜",
        SYSTEM..=LARGE => SIZES[(id - SYSTEM) as usize].1,
        GRID_SYSTEM => "跟随系统",
        GRID_COMPACT => "紧凑",
        GRID_STANDARD => "标准",
        GRID_LOOSE => "宽松",
        GRID_CUSTOM => "自定义",
        GRID_WIDTH => "桌面网格宽度",
        GRID_HEIGHT => "桌面网格高度",
        PLAIN..=DARK => LABELS[(id - PLAIN) as usize].1,
        BADGES => "显示角标",
        CHECKS => "显示复选框",
        SHOW_LABELS => "显示图标文字",
        WALLPAPER_BLUR => "实时模糊壁纸",
        FAMILY_TITLE => "字体",
        POINTS_TITLE => "字号",
        PLATE_TITLE => "底色",
        RENDERER_TITLE => "右键菜单",
        WINDOWS_MENU => "Windows 原生",
        CUSTOM_MENU => "自绘",
        ORGANIZE => "菜单整理",
        DESKTOP_SUBMENU => "显示桌面管理",
        RESET => "全部显示",
        RESTORE => "恢复未识别项",
        ADD_ITEM => "添加项目",
        GROUP => "一键收纳",
        MOVE => "移动到",
        MORE => "编辑",
        ADJUST => "调整",
        ICONS => "图标样式",
        ICON_SCOPE => "全部图标",
        ICON_RESET => "还原",
        SHAPE..=SHAPE_END => ["原始", "圆形", "圆角", "方形"][(id - SHAPE) as usize],
        PLATE..=PICK => [
            "无",
            "圆形",
            "圆角",
            "方形",
            "系统",
            "圆形",
            "圆角",
            "无",
            "系统",
            "填充",
            "描边",
            "填充描边",
            "系统",
            "圆形",
            "方形",
            "跟随主题",
            "自定义",
        ][(id - PLATE) as usize],
        OPACITY => "不透明度",
        RADIUS => "底板圆角",
        SAVE => "保存",
        CANCEL => "取消",
        _ => "",
    }
}

pub fn appearance() -> impl Iterator<Item = i32> {
    (APPEAR..=MENUS)
        .chain(FIRST_THEME..=LAST_THEME)
        .chain(RENDERER_TITLE..=CUSTOM_MENU)
        .chain([DAY, NIGHT, WALLPAPER_BLUR])
        .chain(SYSTEM..=LARGE)
        .chain(GRID_SYSTEM..=GRID_HEIGHT)
        .chain([BADGES, CHECKS, SHOW_LABELS])
        .chain([FAMILY_TITLE, FAMILY, POINTS_TITLE, POINTS, PLATE_TITLE])
        .chain(PLAIN..=DARK)
        .chain(ORGANIZE..=DESKTOP_SUBMENU)
}

pub fn controls() -> impl Iterator<Item = i32> {
    appearance().chain(ICONS..=ADJUST).chain([
        SCOPE, SEARCH, ADD_ITEM, GROUP, MOVE, MORE, TREE, NOTICE, RESTORE, RESET, SAVE, CANCEL,
    ])
}

/// Notices and their recovery action are shown after rebuilding the tree.
pub fn visible(id: i32, page: i32, design: Design, organize: bool) -> bool {
    match id {
        HISTORY..=OPEN_ARCHIVE_FOLDER => page == ARCHIVES,
        SAVE => page != ARCHIVES,
        ICONS => page == APPEAR,
        ICON_SCOPE..=ADJUST => page == ICONS,
        SYSTEM..=PLATE_TITLE | GRID_SYSTEM..=GRID_HEIGHT => page == APPEAR,
        FIRST_THEME..=LAST_THEME | RENDERER_TITLE..=CUSTOM_MENU => page == THEME,
        DAY | NIGHT => page == THEME && design.theme().supports_scheme(),
        WALLPAPER_BLUR => page == THEME && design.capabilities().wallpaper_blur,
        ORGANIZE..=DESKTOP_SUBMENU => page == MENUS,
        SCOPE..=TREE | ADD_ITEM..=MORE => page == MENUS && organize,
        NOTICE | RESTORE => false,
        _ => true,
    }
}
