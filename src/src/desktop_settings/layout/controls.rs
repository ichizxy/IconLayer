//! Global settings control identities, labels and keyboard order.
use crate::{Design, IconSize, LabelStyle, MenuMaterial, Mode};

// Stable control IDs; keep each radio group contiguous in both ID and tab order.
pub const SAVE: i32 = 1;
pub const CANCEL: i32 = 2;
pub const APPEAR: i32 = 10;
pub const MENUS: i32 = 11;
pub const FIRST_DESIGN: i32 = 14;
pub const LAST_DESIGN: i32 = FIRST_DESIGN + Design::ALL.len() as i32 - 1;
pub const DAY: i32 = 20;
const _: () = assert!(LAST_DESIGN < DAY);
pub const NATIVE: i32 = DAY + Mode::ALL.len() as i32 - 1;
const _: () = assert!(NATIVE < DEFAULT_BG);
pub const DEFAULT_BG: i32 = 24;
pub const GLASS: i32 = DEFAULT_BG + MATERIALS.len() as i32 - 1;
const _: () = assert!(GLASS < SYSTEM);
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
pub const MATERIALS: [(MenuMaterial, &str); 4] = [
    (MenuMaterial::Default, "默认"),
    (MenuMaterial::Cloud, "水云"),
    (MenuMaterial::Acrylic, "亚克力"),
    (MenuMaterial::Glass, "玻璃"),
];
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
        MENUS => "右键菜单",
        FIRST_DESIGN..=LAST_DESIGN => Design::ALL[(id - FIRST_DESIGN) as usize].label(),
        DAY..=NATIVE => Mode::ALL[(id - DAY) as usize].label(),
        DEFAULT_BG..=GLASS => MATERIALS[(id - DEFAULT_BG) as usize].1,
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
    // Shift+Tab from the initial page tab reaches the design picker. Tab
    // still leads straight to that page's first setting.
    (FIRST_DESIGN..=LAST_DESIGN)
        .chain([APPEAR, MENUS])
        .chain(DAY..=NATIVE)
        .chain(DEFAULT_BG..=GLASS)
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
pub fn visible(id: i32, menus: bool, design: Design) -> bool {
    match id {
        DAY..=PLATE_TITLE => !menus,
        WALLPAPER_BLUR => !menus && design.capabilities().wallpaper_blur,
        SCOPE..=TREE | NEW_FOLDER..=MORE => menus,
        NOTICE | RESTORE => false,
        _ => true,
    }
}
