use super::*;
use crate::domain::{
    preferences::FrameRate,
    presentation::{BoxPresentation, FilenameVisibility, SortKey, ViewMode},
};

pub(super) struct Context {
    pub folder_parent: bool,
    pub folder_allowed: bool,
    pub pass: bool,
    pub display: BoxPresentation,
    pub filenames: FilenameVisibility,
    pub extension: Option<String>,
    pub selected: bool,
    pub local_selected: bool,
    pub classification_only: bool,
    pub rate: FrameRate,
}

/// Menus own their submenus after insertion; the root is destroyed exactly once
/// after the nested native message loop, with no application borrow held.
pub(super) unsafe fn show(
    window: HWND,
    targets: &[(u64, String)],
    context: &Context,
    anchor: Option<POINT>,
) -> u32 {
    unsafe {
        let root = CreatePopupMenu();
        if root.is_null() {
            return 0;
        }
        let add = |menu, id, title: &str, checked| {
            AppendMenuW(
                menu,
                MF_STRING | if checked { MF_CHECKED } else { 0 },
                id,
                wide(title).as_ptr(),
            );
        };
        let attach = |menu: HMENU, title: &str| {
            if !menu.is_null() {
                AppendMenuW(root, MF_POPUP, menu as usize, wide(title).as_ptr());
            }
        };
        let views = CreatePopupMenu();
        if !views.is_null() {
            for (i, mode) in ViewMode::ALL.into_iter().enumerate() {
                add(views, 50 + i, mode.label(), context.display.view == mode);
            }
        }
        if context.display.desktop.is_none() && context.display.dock.is_none() {
            add(views, 86, "盒内自由布局", context.display.free.enabled);
        }
        attach(views, "查看");
        if !targets.is_empty() {
            let sorts = CreatePopupMenu();
            if !sorts.is_null() {
                for (i, key) in SortKey::ALL.into_iter().enumerate() {
                    add(sorts, 40 + i, key.label(), context.display.sort == key);
                }
                AppendMenuW(sorts, MF_SEPARATOR, 0, null());
                add(sorts, 44, "倒序", context.display.descending);
            }
            attach(sorts, "排序");
            let visibility = CreatePopupMenu();
            if !visibility.is_null() {
                if context.local_selected {
                    add(visibility, 46, "隐藏本盒所选图标", false);
                }
                add(
                    visibility,
                    47,
                    "显示已隐藏图标",
                    context.display.show_hidden,
                );
                add(visibility, 48, "取消本盒全部隐藏", false);
                AppendMenuW(visibility, MF_SEPARATOR, 0, null());
                add(
                    visibility,
                    56,
                    "隐藏快捷方式后缀",
                    context.filenames.hide_shortcut_extension,
                );
                if let Some(ext) = &context.extension {
                    add(
                        visibility,
                        57,
                        &format!("隐藏 .{ext} 后缀"),
                        !context.filenames.extensions.get(ext).copied().unwrap_or(
                            !(context.filenames.hide_shortcut_extension
                                && matches!(ext.as_str(), "lnk" | "url")),
                        ),
                    );
                }
                add(visibility, 59, "恢复后缀显示默认值", false);
            }
            attach(visibility, "图标与名称");
        }
        let appearance = CreatePopupMenu();
        if !appearance.is_null() {
            if !targets.is_empty() {
                add(appearance, 85, "编辑外观…", false);
            }
            add(appearance, 1, "空白鼠标穿透", context.pass);
            for (id, title) in [(2, "背景完全透明"), (3, "背景半透明"), (4, "背景深色")]
            {
                add(appearance, id, title, false);
            }
            let rates = CreatePopupMenu();
            if !rates.is_null() {
                for (i, rate) in FrameRate::ALL.into_iter().enumerate() {
                    add(
                        rates,
                        30 + i,
                        &format!("{} 帧/秒", rate.fps()),
                        context.rate == rate,
                    );
                }
                AppendMenuW(
                    appearance,
                    MF_POPUP,
                    rates as usize,
                    wide("动画帧率").as_ptr(),
                );
            }
        }
        attach(appearance, "外观与交互");
        let layout = CreatePopupMenu();
        if !layout.is_null() {
            add(layout, 45, "固定位置与大小", context.display.locked);
            add(
                layout,
                70,
                "屏幕与盒子边缘吸附",
                context.display.snapping.edges,
            );
            AppendMenuW(layout, MF_SEPARATOR, 0, null());
            for (i, step) in crate::domain::layout_snap::GridStep::ALL
                .into_iter()
                .enumerate()
            {
                add(
                    layout,
                    71 + i,
                    step.label(),
                    context.display.snapping.grid == step,
                );
            }
        }
        if !targets.is_empty() && !layout.is_null() {
            let layers = CreatePopupMenu();
            if !layers.is_null() {
                for (id, label) in [
                    (75, "前移一层"),
                    (76, "后移一层"),
                    (77, "移到盒子最前"),
                    (78, "移到盒子最后"),
                    (79, "恢复全部默认层序"),
                ] {
                    add(layers, id, label, false);
                }
                AppendMenuW(layout, MF_POPUP, layers as usize, wide("显示层级").as_ptr());
            }
        }
        attach(layout, "布局");
        if !targets.is_empty() {
            add(root, 80, "Dock 设置…", context.display.dock.is_some());
        }
        add(root, 49, "恢复本盒显示设置", false);
        if !targets.is_empty() {
            AppendMenuW(root, MF_SEPARATOR, 0, null());
            if context.folder_allowed {
                add(root, 82, "新建虚拟文件夹…", false);
            }
            if context.folder_parent {
                add(root, 83, "关闭文件夹", false);
                add(root, 84, "移出为独立盒子", false);
            }
            add(root, 16, "撤销 (Ctrl+Z)", false);
            let boxes = CreatePopupMenu();
            if !boxes.is_null() {
                for (id, title) in [
                    (10, "新建分类盒子…"),
                    (11, "映射目录…"),
                    (81, "新建 Dock…"),
                    (12, "重命名…"),
                    (13, "解散盒子…"),
                    (15, "分类规则…"),
                    (17, "设置…"),
                ] {
                    if context.display.desktop.is_none() || !matches!(id, 12 | 13) {
                        add(boxes, id, title, false);
                    }
                }
            }
            attach(boxes, "整理与设置");
            let maintenance = CreatePopupMenu();
            if !maintenance.is_null() {
                for (id, title) in [
                    (60, "创建本地备份"),
                    (61, "恢复本地备份…"),
                    (62, "清理已失效映射 · 保留文件"),
                ] {
                    add(maintenance, id, title, false);
                }
            }
            attach(maintenance, "备份与维护");
            if context.selected {
                let groups = CreatePopupMenu();
                if !groups.is_null() {
                    for (i, (_, name)) in targets.iter().enumerate() {
                        add(groups, 100 + i, name, false);
                    }
                }
                attach(groups, "归到分类盒子 · 不移动文件");
                if context.classification_only {
                    add(root, 14, "解除映射／手动归属", false);
                }
            }
        }
        add(root, 6, "刷新", false);
        add(root, 5, "退出", false);
        let mut point = anchor.unwrap_or_default();
        if anchor.is_none() {
            GetCursorPos(&mut point);
        }
        let result = TrackPopupMenu(
            root,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            window,
            null(),
        );
        DestroyMenu(root);
        result as u32
    }
}
