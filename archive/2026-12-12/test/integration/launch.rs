#![cfg(windows)]
use std::{fs, process::Command};

#[test]
fn gui_executable_preserves_redirected_output_errors_and_exit_status() {
    let executable = env!("CARGO_BIN_EXE_desktop-organizer");
    let help = Command::new(executable).arg("--help").output().unwrap();
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    assert!(text.contains("无参数启动"));
    assert!(text.contains("--workspace"));
    assert!(help.stderr.is_empty());

    let invalid = Command::new(executable)
        .args(["--unknown-launch-test", "--smoke-test"])
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(1));
    assert!(invalid.stdout.is_empty());
    assert!(
        String::from_utf8(invalid.stderr)
            .unwrap()
            .contains("未知参数")
    );
    let status = Command::new(executable)
        .arg("--running-status")
        .output()
        .unwrap();
    assert!(status.status.success());
    assert!(status.stderr.is_empty());
    let snapshot: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    assert!(snapshot["running"].is_boolean());
    assert!(snapshot["surfaces"].is_array());
    assert!(snapshot["mode"].as_str().unwrap().contains("read-only"));
}

#[test]
fn windows_binary_uses_gui_subsystem_without_a_new_console() {
    let executable = fs::read(env!("CARGO_BIN_EXE_desktop-organizer")).unwrap();
    assert_eq!(&executable[..2], b"MZ");
    let pe_offset = u32::from_le_bytes(executable[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&executable[pe_offset..pe_offset + 4], b"PE\0\0");
    let subsystem_offset = pe_offset + 24 + 68;
    let subsystem = u16::from_le_bytes(
        executable[subsystem_offset..subsystem_offset + 2]
            .try_into()
            .unwrap(),
    );
    assert_eq!(subsystem, 2, "expected IMAGE_SUBSYSTEM_WINDOWS_GUI");
}
