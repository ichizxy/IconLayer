//! Actual dialog fixtures; never commit edits or change OS preferences.
use super::*;
use crate::{
    domain::{organizer::Config, preferences::FrameRate},
    ui::settings::SettingsDraft,
};
fn draft() -> SettingsDraft {
    SettingsDraft {
        double_click_desktop: true,
        enabled: true,
        shown: true,
        hotkey: true,
        shortcuts: Default::default(),
        page: Default::default(),
        appearance: crate::ui::appearance::AppearanceDraft {
            boxes: vec![
                crate::ui::appearance::AppearanceItem {
                    id: 1,
                    name: "同名盒子".into(),
                    value: None,
                },
                crate::ui::appearance::AppearanceItem {
                    id: u64::MAX,
                    name: "同名盒子".into(),
                    value: Some({
                        let mut style = crate::domain::appearance::Appearance::light();
                        style.body.opacity = 1;
                        style
                    }),
                },
            ],
            ..Default::default()
        },
        docks: vec![
            crate::ui::dock::DockItem {
                id: 1,
                name: "其他".into(),
                draft: Default::default(),
            },
            crate::ui::dock::DockItem {
                id: u64::MAX,
                name: "其他".into(),
                draft: crate::ui::dock::DockDraft {
                    options: Some(crate::domain::dock::DockOptions {
                        icon_size: 64,
                        show_names: true,
                        zoom: true,
                        zoom_percent: 275,
                        influence_radius: 239,
                        transition_ms: 350,
                        name_size: 27,
                        ..Default::default()
                    }),
                    opacity: 1,
                    ..Default::default()
                },
            },
        ],
        layers: vec![
            crate::ui::settings::LayerItem {
                id: 2,
                name: "文档".into(),
            },
            crate::ui::settings::LayerItem {
                id: 1,
                name: "其他".into(),
            },
        ],
        layer_defaults: vec![2, 1],
        animation_fps: FrameRate::Fps90,
        startup: None,
        startup_note: "界面验证模式：不写启动项、配置或文件。".into(),
        error: String::new(),
    }
}
fn targets(config: &Config) -> Vec<(u64, String)> {
    config
        .groups
        .iter()
        .map(|g| (g.id, g.name.clone()))
        .collect()
}
pub(in crate::platform::windows) fn probe() -> AppResult<()> {
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
    };
    window::verify_show()?;
    let config = Config::default();
    let cycle = || -> AppResult<()> {
        edit_text(
            "命名布局检查",
            "名称",
            "含中文、空格与较长名称的分组",
            120,
            true,
        )?;
        settings::probe(draft())?;
        dock::probe()?;
        rules::probe(config.rules.clone(), targets(&config))?;
        Ok(())
    };
    let counts = || unsafe {
        (
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
        )
    };
    cycle()?; // Warm native font/control caches before counting resources.
    let before = counts();
    for _ in 0..6 {
        cycle()?;
    }
    let after = counts();
    if before != after {
        return Err(format!("对话框资源增长 {before:?} → {after:?}").into());
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "dialog_checks":"passed","forms":["text","settings","rules","dock"],"cycles":6,
            "settings_pages":["常规","盒子/动画","运行/快捷键","运行/开机启动","盒子/显示顺序","盒子/Dock","盒子/外观"],
            "appearance_inheritance_identity_precision_validation_and_cancel":true,
            "async_theme_export_import_draft_and_newer_edit_guard":true,
            "explicit_zero_percent_is_zero":true,
            "theme_dialog_picker_gesture":"not tested",
            "dock_draft_identity_precision_validation_and_cancel":true,
            "layer_buttons_and_reset":true,
            "native_hotkey_controls":true,"restore_defaults_and_duplicate_validation":true,"cancel_unchanged":true,
            "explicit_dialog_visible":true,
            "simulated_dpi":[96,120,144,192,288],"controls_and_fonts_scaled":true,
            "draft_and_selection_preserved":true,"overflow_buttons_reachable":true,
            "gdi_before":before.0,"gdi_after":after.0,"user_before":before.1,"user_after":after.1,
            "display_settings_changed":false,"settings_committed":false,
            "physical_mixed_dpi":"not tested"
        }))?
    );
    Ok(())
}
pub(in crate::platform::windows) fn preview() -> AppResult<()> {
    let config = Config::default();
    text(
        "对话框验证 · 命名",
        "输入任意名称，确定或取消后进入设置；不会保存。",
        "测试分组",
        120,
    )?;
    edit_settings(draft(), None, None)?;
    edit_rules(config.rules.clone(), targets(&config))?;
    println!("对话框预览已关闭，未保存配置、修改文件或启动项。");
    Ok(())
}
