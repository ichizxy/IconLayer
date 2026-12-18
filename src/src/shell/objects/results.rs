//! BHID_SFUIObject requires siblings. Make real siblings in a private Shell
//! results view, never by truncating paths or changing the Explorer selection.
use super::*;
use windows::{
    Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP},
    core::w,
};

struct Host(HWND);
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct Browser(IExplorerBrowser);
impl Drop for Browser {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Destroy();
        }
    }
}

pub(super) fn menu<T: Interface>(ids: &[Pidl], owner: HWND) -> AppResult<T> {
    unsafe {
        // The results folder only accepts AddIDList in an initialized view.
        // Its hidden parent is independent of the real menu/dialog owner.
        let host = Host(
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .map_err(error)?,
        );
        let browser: IExplorerBrowser =
            CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER).map_err(error)?;
        browser
            .SetOptions(EBO_NOPERSISTVIEWSTATE | EBO_NAVIGATEONCE | EBO_NOTRAVELLOG)
            .map_err(error)?;
        browser
            .Initialize(host.0, &Default::default(), None)
            .map_err(error)?;
        let browser = Browser(browser);
        browser
            .0
            .FillFromObject(None, EBF_NODROPTARGET)
            .map_err(error)?;
        let view: IFolderView = browser.0.GetCurrentView().map_err(error)?;
        let results: IResultsFolder = view.GetFolder().map_err(error)?;
        let folder: IShellFolder = results.cast().map_err(error)?;
        let mut owned = Vec::with_capacity(ids.len());
        for id in ids {
            let mut child = Pidl(ptr::null_mut());
            results
                .AddIDList(id.ptr(), Some(&mut child.0))
                .map_err(error)?;
            if child.0.is_null()
                || ILGetSize(Some(child.ptr())) <= 2
                || ILFindLastID(child.ptr()) != child.0
            {
                return Err("跨目录选区缺少有效子项".into());
            }
            owned.push(child);
        }
        let children: Vec<_> = owned.iter().map(Pidl::ptr).collect();
        let data: IDataObject = folder
            .GetUIObjectOf(owner, &children, None)
            .map_err(error)?;
        let actual: IShellItemArray = SHCreateShellItemArrayFromDataObject(&data).map_err(error)?;
        verify(ids, &actual)?;
        folder.GetUIObjectOf(owner, &children, None).map_err(error)
    }
}

fn verify(ids: &[Pidl], actual: &IShellItemArray) -> AppResult<()> {
    unsafe {
        if actual.GetCount().map_err(error)? as usize != ids.len() {
            return Err("跨目录选区数量不一致".into());
        }
        for (i, id) in ids.iter().enumerate() {
            // Result PIDLs wrap the source. Resolve the absolute parsing name
            // back into its own namespace before comparing Shell identities.
            let item = actual.GetItemAt(i as u32).map_err(error)?;
            let name = item
                .GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
                .map_err(error)?;
            let mut source = Pidl(ptr::null_mut());
            let parsed = SHParseDisplayName(name, None, &mut source.0, 0, None);
            CoTaskMemFree(Some(name.0.cast()));
            parsed.map_err(error)?;
            if source.0.is_null() || !ILIsEqual(id.ptr(), source.ptr()).as_bool() {
                return Err("跨目录选区身份不一致".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn menu_siblings_and_same_name_across_parents() -> AppResult<()> {
        let _sta = crate::shell::Apartment::enter()?;
        let root = std::env::temp_dir().join(format!("icon-layer-results-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let left = root.join("sample.txt");
        let right = root.join("other").join("sample.txt");
        let sibling = root.join("second.txt");
        fs::create_dir(right.parent().unwrap()).unwrap();
        for path in [&left, &right, &sibling] {
            fs::write(path, []).unwrap();
        }
        let check = || -> AppResult<()> {
            let ids = [Pidl::new(left.as_os_str())?, Pidl::new(right.as_os_str())?];
            for wrong in [vec![ids[0].ptr()], vec![ids[0].ptr(), ids[1].ptr()]] {
                let array = unsafe { SHCreateShellItemArrayFromIDLists(&wrong) }.map_err(error)?;
                assert!(
                    verify(
                        &[
                            Pidl::new(left.as_os_str())?,
                            Pidl::new(sibling.as_os_str())?
                        ],
                        &array
                    )
                    .is_err()
                );
            }
            for other in [&sibling, &right] {
                let items = [
                    left.clone().into_os_string(),
                    other.clone().into_os_string(),
                ];
                let _menu: IContextMenu = selection(&items, HWND::default())?;
            }
            Ok(())
        };
        let result = check();
        for path in [&left, &right, &sibling] {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(right.parent().unwrap()).unwrap();
        fs::remove_dir(root).unwrap();
        result
    }
}
