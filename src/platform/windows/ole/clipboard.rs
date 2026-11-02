use super::data::{file_data, set_effect};
use crate::domain::catalog::ItemTarget;
use std::collections::BTreeSet;
use windows::Win32::{
    System::{
        Com::IDataObject,
        Ole::{DROPEFFECT_COPY, OleFlushClipboard, OleSetClipboard},
    },
    UI::Shell::CFSTR_PREFERREDDROPEFFECT,
};

fn copy_data(targets: &[ItemTarget]) -> Result<IDataObject, String> {
    if targets.is_empty() || targets.len() > super::data::MAX_PATHS {
        return Err("复制需要 1–8192 个文件项目".into());
    }
    let mut seen = BTreeSet::new();
    let mut paths = Vec::new();
    for target in targets {
        let path = target
            .file_path()
            .ok_or("系统虚拟项目暂不支持键盘复制；剪贴板未更改")?;
        if seen.insert(path.to_owned()) {
            paths.push(path.to_owned());
        }
    }
    // CF_HDROP contains names only. No Shell source object can return MOVE
    // receipts or perform source-side deletion for this copy command.
    let data = file_data(&paths)?;
    set_effect(&data, CFSTR_PREFERREDDROPEFFECT, DROPEFFECT_COPY)?;
    Ok(data)
}

pub(in crate::platform::windows) fn copy_files(targets: &[ItemTarget]) -> Result<(), String> {
    let data = copy_data(targets)?;
    unsafe {
        OleSetClipboard(&data).map_err(|e| format!("无法写入剪贴板：{e}"))?;
        // All formats are already in memory, so the clipboard survives app exit
        // without fetching file contents or holding a live source COM object.
        OleFlushClipboard().map_err(|e| format!("文件路径已放入剪贴板，但退出后保留失败：{e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_copy_payload_roundtrips_unicode_and_only_offers_copy() {
        let _ole = super::super::Apartment::new().unwrap();
        let root = std::env::current_dir()
            .unwrap()
            .join("test/output/clipboard-payload-not-created");
        let paths = vec![root.join("中文 文件.txt"), root.join("子目录/😀.txt")];
        let targets = vec![
            paths[0].clone().into(),
            paths[1].clone().into(),
            paths[0].clone().into(),
        ];
        let data = copy_data(&targets).unwrap();
        assert_eq!(super::super::data::read_paths(&data).unwrap(), paths);
        assert_eq!(
            super::super::data::effect_feedback(&data, CFSTR_PREFERREDDROPEFFECT),
            Some(DROPEFFECT_COPY)
        );
        assert!(!root.exists());
        // Deliberately never calls OleSetClipboard: user clipboard is untouched.
    }
    #[test]
    fn mixed_namespace_and_invalid_paths_are_rejected_before_clipboard_write() {
        let _ole = super::super::Apartment::new().unwrap();
        let file = std::env::current_dir().unwrap().join("sample.txt");
        assert!(copy_data(&[file.into(), ItemTarget::Shell("::{virtual}".into())]).is_err());
        assert!(copy_data(&[std::path::PathBuf::from("relative.txt").into()]).is_err());
        assert!(copy_data(&[]).is_err());
    }
}
