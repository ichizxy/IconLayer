//! Ordered, opt-in caption rules for one-click grouping. Products are the
//! canonical folder names. Prefixes use lowercase ASCII and contain any
//! required separator (including the trailing space in English actions).

pub(super) const PRODUCTS: &[&str] = &[
    "火绒",
    "360安全卫士",
    "360杀毒",
    "360压缩",
    "腾讯电脑管家",
    "百度网盘",
    "迅雷",
    "QQ音乐",
    "微信",
    "WinRAR",
    "7-Zip",
    "Bandizip",
    "Microsoft Defender",
    "OneDrive",
    "Visual Studio Code",
    "Notepad++",
    "WPS Office",
    "Git",
];

pub(super) const PREFIXES: &[&str] = &[
    "使用",
    "通过",
    "用",
    "打开",
    "添加到",
    "发送到",
    "上传到",
    "保存到",
    "分享到",
    "在",
    "open with ",
    "scan with ",
    "edit with ",
];
