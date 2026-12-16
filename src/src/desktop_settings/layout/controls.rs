//! Global settings control identities, labels and keyboard order.
use crate::{Design, IconSize, LabelStyle, Mode};

// Stable control IDs; keep each radio group contiguous in both ID and tab order.
pub const SAVE: i32 = 1;
pub const CANCEL: i32 = 2;
pub const APPEAR: i32 = 10;
pub const THEME: i32 = 11;
pub const MENUS: i32 = 12;
pub const DAY: i32 = 20;
pub const NATIVE: i32 = DAY + Mode::ALL.len() as i32 - 1;
const _: () = assert!(NATIVE < SYSTEM);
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
pub const NEW_FOLDER: i32 = 56;
pub const GROUP: i32 = 57;
pub const MOVE: i32 = 58;
pub const MORE: i32 = 59;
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
        DAY..=NATIVE => Mode::ALL[(id - DAY) as usize].label(),
        SYSTEM..=LARGE => SIZES[(id - SYSTEM) as usize].1,
        PLAIN..=DARK => LABELS[(id - PLAIN) as usize].1,
        BADGES => "显示角标",
        CHECKS => "显示复选框",
        SHOW_LABELS => "显示图标文字",
        WALLPAPER_BLUR => "实时模糊壁纸",
        FAMILY_TITLE => "字体",
        POINTS_TITLE => "字号",
        PLATE_TITLE => "底色",
        RESET => "显示全部菜单项",
        RESTORE => "恢复未识别项",
        NEW_FOLDER => "新建文件夹",
        GROUP => "一键收纳",
        MOVE => "移动到",
        MORE => "更多",
        SAVE => "保存",
        CANCEL => "取消",
        _ => "",
    }
}

pub fn appearance() -> impl Iterator<Item = i32> {
    (APPEAR..=MENUS)
        .chain(DAY..=NATIVE)
        .chain(SYSTEM..=LARGE)
        .chain([BADGES, CHECKS, SHOW_LABELS])
        .chain([FAMILY_TITLE, FAMILY, POINTS_TITLE, POINTS, PLATE_TITLE])
        .chain(PLAIN..=DARK)
        .chain([WALLPAPER_BLUR])
}

pub fn controls() -> impl Iterator<Item = i32> {
    appearance().chain([
        SCOPE, SEARCH, NEW_FOLDER, GROUP, MOVE, MORE, TREE, NOTICE, RESTORE, RESET, SAVE, CANCEL,
    ])
}

/// Notices and their recovery action are shown after rebuilding the tree.
pub fn visible(id: i32, page: i32, design: Design) -> bool {
    match id {
        SYSTEM..=PLATE_TITLE => page == APPEAR,
        DAY..=NATIVE => page == THEME,
        WALLPAPER_BLUR => page == THEME && design.capabilities().wallpaper_blur,
        SCOPE..=TREE | NEW_FOLDER..=MORE => page == MENUS,
        NOTICE | RESTORE => false,
        _ => true,
    }
}
