use desktop_organizer::{
    application::{history::UndoHistory, workspace::Workspace},
    domain::{
        organizer::{Config, Preferences},
        shortcuts::*,
    },
};

fn custom() -> Shortcuts {
    Shortcuts {
        toggle_boxes: Some(Chord {
            control: true,
            alt: false,
            shift: true,
            win: false,
            key: Key::Character('B'),
        }),
        toggle_enabled: Some(Chord {
            key: Key::Function(20),
            ..Default::default()
        }),
        open_settings: Some(Chord {
            key: Key::Left,
            win: true,
            ..Default::default()
        }),
        save_backup: None,
    }
}
#[test]
fn old_preferences_keep_the_default_chord_and_enabled_state_while_explicit_clears_survive() {
    let old: Preferences = serde_json::from_str(r#"{"hotkey_enabled":false}"#).unwrap();
    assert!(!old.hotkey_enabled);
    assert_eq!(old.shortcuts, Shortcuts::default());
    let empty: Shortcuts = serde_json::from_str(r#"{"toggle_boxes":null}"#).unwrap();
    assert_eq!(empty.active().count(), 0);
    assert_eq!(
        serde_json::from_slice::<Shortcuts>(&serde_json::to_vec(&empty).unwrap()).unwrap(),
        empty
    );
}
#[test]
fn validation_rejects_duplicates_reserved_and_unmodified_typing_but_accepts_supported_combinations()
{
    custom().validate().unwrap();
    let mut duplicate = Shortcuts::default();
    duplicate.open_settings = duplicate.toggle_boxes;
    let message = duplicate.validate().unwrap_err();
    assert!(message.contains("Ctrl+Alt+D") && message.contains("打开设置"));
    for chord in [
        Chord {
            key: Key::Function(12),
            ..Default::default()
        },
        Chord {
            key: Key::Function(0),
            ..Default::default()
        },
        Chord {
            key: Key::Function(25),
            ..Default::default()
        },
        Chord {
            key: Key::Character('d'),
            ..Default::default()
        },
        Chord {
            key: Key::Character('界'),
            ..Default::default()
        },
        Chord {
            control: false,
            alt: false,
            shift: false,
            win: false,
            key: Key::Character('D'),
        },
        Chord {
            control: true,
            alt: true,
            key: Key::Delete,
            ..Default::default()
        },
        Chord {
            control: false,
            alt: true,
            key: Key::Function(4),
            ..Default::default()
        },
    ] {
        assert!(chord.validate().is_err(), "{chord:?}");
    }
    assert!(
        Chord {
            control: false,
            alt: false,
            key: Key::Function(24),
            ..Default::default()
        }
        .validate()
        .is_ok()
    );
}
#[test]
fn invalid_binding_edits_are_atomic_and_config_validation_protects_loaded_data() {
    let mut model = Workspace::new(Config::default(), Vec::new()).unwrap();
    let before = serde_json::to_vec(model.config()).unwrap();
    let mut invalid = Shortcuts::default();
    invalid.save_backup = invalid.toggle_boxes;
    assert!(model.set_shortcuts(invalid.clone()).is_err());
    assert_eq!(serde_json::to_vec(model.config()).unwrap(), before);
    let mut bad = model.config().clone();
    bad.preferences.shortcuts = invalid;
    assert!(bad.validate().is_err());
}
#[test]
fn shortcuts_roundtrip_and_backups_restore_them_without_becoming_organization_undo() {
    let mut model = Workspace::new(Config::default(), Vec::new()).unwrap();
    let before = model.config().clone();
    model.set_shortcuts(custom()).unwrap();
    model.set_hotkey_enabled(false);
    let mut history = UndoHistory::default();
    assert!(
        !history
            .record_organization(before.clone(), Default::default(), model.config())
            .unwrap()
    );
    model.restore_organization(before).unwrap();
    assert_eq!(model.config().preferences.shortcuts, custom());
    assert!(!model.config().preferences.hotkey_enabled);
    let backup = model.backup_snapshot().unwrap();
    let restored: Config = serde_json::from_slice(&serde_json::to_vec(&backup).unwrap()).unwrap();
    model.set_shortcuts(Shortcuts::default()).unwrap();
    model.set_hotkey_enabled(true);
    model.restore_backup(restored, &[]).unwrap();
    assert_eq!(model.config().preferences.shortcuts, custom());
    assert!(!model.config().preferences.hotkey_enabled);
}
#[test]
fn all_actions_can_be_cleared_reassigned_and_reset_with_stable_labels() {
    let mut shortcuts = custom();
    for action in ShortcutAction::ALL {
        shortcuts.set(action, None);
    }
    shortcuts.validate().unwrap();
    assert_eq!(shortcuts.active().count(), 0);
    shortcuts = Shortcuts::default();
    assert_eq!(shortcuts.active().count(), 1);
    assert_eq!(
        shortcuts.get(ShortcutAction::ToggleBoxes).unwrap().label(),
        "Ctrl+Alt+D"
    );
    for action in ShortcutAction::ALL {
        assert!(!action.label().is_empty());
    }
}
