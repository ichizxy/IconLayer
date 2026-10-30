use super::{native_path, wide};
use crate::{application::AppResult, domain::catalog::ItemTarget};
use windows::{
    Win32::UI::Shell::{Common::ITEMIDLIST, *},
    core::PCWSTR,
};

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::System::Com::CoTaskMemFree(self.0.cast()) }
    }
}
pub(super) fn apply(target: &ItemTarget, name: &str) -> AppResult<ItemTarget> {
    crate::domain::filename::validate(name)?;
    let path = target
        .file_path()
        .filter(|p| p.is_absolute())
        .ok_or("目前仅支持真实文件/目录重命名")?;
    let parent_path = path.parent().ok_or("不能重命名文件系统根目录")?;
    if path.file_name().is_none() {
        return Err("不能重命名文件系统根目录".into());
    }
    let destination = parent_path.join(name);
    if destination == path {
        return Ok(target.clone());
    }
    // Refuse conflicts rather than asking Shell to resolve/replace a destination.
    // Case-only renames are also rejected for now when the destination exists.
    if std::fs::symlink_metadata(&destination).is_ok() {
        return Err("目标名称已存在，未覆盖任何文件".into());
    }
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(native_path(path).as_ptr()), None)?;
        let parent = item.GetParent()?;
        let folder: IShellFolder = parent.BindToHandler(None, &BHID_SFObject)?;
        let absolute = Pidl(SHGetIDListFromObject(&item)?);
        let mut renamed = Pidl(std::ptr::null_mut());
        folder.SetNameOf(
            None,
            ILFindLastID(absolute.0),
            PCWSTR(wide(name).as_ptr()),
            SHGDNF(SHGDN_INFOLDER.0 | SHGDN_FORPARSING.0),
            Some(&mut renamed.0),
        )?;
    }
    Ok(destination.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{
        ports::FileCatalog,
        shell_worker::{ShellEvent, ShellWorker},
    };
    #[test]
    fn worker_renames_chinese_files_without_overwrite_or_content_changes() {
        let root = std::env::current_dir()
            .unwrap()
            .join("test/output/shell-rename")
            .join(format!(
                "{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&root).unwrap();
        let old = root.join("原文.txt");
        std::fs::write(&old, b"unchanged content").unwrap();
        std::fs::write(root.join("existing.txt"), b"existing destination").unwrap();
        let before = crate::platform::windows::catalog::WindowsCatalog
            .scan(&root)
            .items
            .into_iter()
            .find(|i| i.target.file_path() == Some(old.as_path()))
            .unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let worker = ShellWorker::start(super::super::WindowsShell::create, move || {
            let _ = send.send(());
        })
        .unwrap();
        let original: ItemTarget = old.clone().into();
        worker
            .rename(original.clone(), "existing.txt".into())
            .unwrap();
        receive
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert!(matches!(
            &worker.drain()[0],
            ShellEvent::Renamed { result: Err(_), .. }
        ));
        assert_eq!(
            std::fs::read(root.join("existing.txt")).unwrap(),
            b"existing destination"
        );
        worker
            .rename(original.clone(), "中文新名称.txt".into())
            .unwrap();
        receive
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let destination = root.join("中文新名称.txt");
        match &worker.drain()[0] {
            ShellEvent::Renamed {
                target,
                result: Ok(renamed),
            } => {
                assert_eq!(target, &original);
                assert_eq!(renamed.file_path(), Some(destination.as_path()));
            }
            _ => panic!("expected successful rename"),
        }
        assert!(!old.exists());
        assert_eq!(std::fs::read(&destination).unwrap(), b"unchanged content");
        let after = crate::platform::windows::catalog::WindowsCatalog
            .scan(&root)
            .items
            .into_iter()
            .find(|i| i.target.file_path() == Some(destination.as_path()))
            .unwrap();
        assert!(before.metadata.identity.is_some());
        assert_eq!(before.metadata.identity, after.metadata.identity);
        assert!(
            worker
                .rename(destination.into(), "../escape".into())
                .is_err()
        );
    }
}
