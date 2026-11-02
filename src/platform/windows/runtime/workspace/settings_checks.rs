use super::*;
use crate::domain::preferences::FrameRate;

fn draft(model: &Workspace) -> SettingsDraft {
    SettingsDraft {
        enabled: true,
        shown: false,
        double_click_desktop: !model.config().preferences.double_click_desktop,
        hotkey: !model.config().preferences.hotkey_enabled,
        shortcuts: model.config().preferences.shortcuts.clone(),
        animation_fps: FrameRate::Fps30,
        startup: None,
        startup_note: String::new(),
        error: String::new(),
        page: Default::default(),
        layers: model
            .config()
            .groups
            .iter()
            .rev()
            .map(|group| crate::ui::settings::LayerItem {
                id: group.id,
                name: group.name.clone(),
            })
            .collect(),
        layer_defaults: vec![],
        docks: vec![],
        appearance: Default::default(),
    }
}

#[test]
fn all_preferences_are_staged_without_mutating_live_workspace() {
    let model = Workspace::new(Config::default(), vec![]).unwrap();
    let original = serde_json::to_value(model.config()).unwrap();
    let edited = draft(&model);
    let next = stage(&model, &edited).unwrap();
    assert_eq!(serde_json::to_value(model.config()).unwrap(), original);
    assert_eq!(next.config().preferences.hotkey_enabled, edited.hotkey);
    assert_eq!(
        next.config().preferences.double_click_desktop,
        edited.double_click_desktop
    );
    assert_eq!(next.config().preferences.animation_fps, FrameRate::Fps30);
    assert_eq!(next.config().preferences.shortcuts, edited.shortcuts);
    next.config().validate().unwrap();
}

#[test]
fn invalid_late_layer_change_rejects_whole_settings_draft() {
    let model = Workspace::new(Config::default(), vec![]).unwrap();
    let original = serde_json::to_value(model.config()).unwrap();
    let mut edited = draft(&model);
    edited.layers.push(edited.layers[0].clone());
    assert!(stage(&model, &edited).is_err());
    assert_eq!(serde_json::to_value(model.config()).unwrap(), original);
}
