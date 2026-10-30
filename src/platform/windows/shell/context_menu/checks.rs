use super::*;
use std::collections::BTreeSet;

#[test]
fn real_shell_menu_binds_complete_flat_selection_and_rejects_mixed_parents() {
    let _apartment = crate::platform::windows::ole::Apartment::new().unwrap();
    let root = std::env::current_dir()
        .unwrap()
        .join("test/output/shell-menu")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(root.join("子目录")).unwrap();
    let paths = [
        root.join("甲.txt"),
        root.join("乙.txt"),
        root.join("子目录/丙.txt"),
    ];
    for path in &paths {
        std::fs::write(path, "菜单测试，不应修改").unwrap();
    }
    let targets: Vec<_> = paths.iter().cloned().map(ItemTarget::from).collect();
    for selection in [&targets[..1], &targets[..2]] {
        let context = bind(selection).unwrap();
        let menu = Menu(unsafe { CreatePopupMenu() });
        assert!(!menu.0.is_null());
        let count = unsafe {
            context.QueryContextMenu(
                windows::Win32::UI::WindowsAndMessaging::HMENU(menu.0),
                0,
                FIRST,
                LAST,
                CMF_NORMAL,
            )
        };
        count.ok().unwrap();
        assert!(unsafe { GetMenuItemCount(menu.0) } > 0);
        let mut verbs = BTreeSet::new();
        for offset in 0..(count.0 as u32 & 0xffff) {
            let mut text = [0u16; 256];
            if unsafe {
                context.GetCommandString(
                    offset as usize,
                    GCS_VERBW,
                    None,
                    windows::core::PSTR(text.as_mut_ptr().cast()),
                    text.len() as u32,
                )
            }
            .is_ok()
            {
                let length = text.iter().position(|c| *c == 0).unwrap_or(text.len());
                verbs.insert(String::from_utf16_lossy(&text[..length]));
            }
        }
        assert!(
            verbs.contains("copy") && verbs.contains("properties"),
            "{verbs:?}"
        );
    }
    assert!(bind(&[targets[0].clone(), targets[2].clone()]).is_err());
    assert!(bind(&[]).is_err());
    assert!(bind(&[std::path::PathBuf::from("relative.txt").into()]).is_err());
    for path in &paths {
        assert_eq!(std::fs::read_to_string(path).unwrap(), "菜单测试，不应修改");
    }
}
