//! Compare namespace identities, not row order or display strings. Retain
//! HRESULTs for the two calls where S_FALSE and E_NOINTERFACE are evidence.
use super::*;
use crate::{fixture::fixed, shell::Pidl};
use std::{fs::File, io::Read, ptr};
use windows::core::HRESULT;

const NOT_FOUND: HRESULT = HRESULT::from_win32(ERROR_NOT_FOUND.0);

pub(super) struct Pair {
    pub root: Pidl,
    dir: PathBuf,
    children: Vec<Pidl>,
    files: Vec<File>,
    chain: Vec<File>,
}

struct ShellId(*mut ITEMIDLIST);
impl Drop for ShellId {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

fn pidl(item: &IShellItem) -> AppResult<ShellId> {
    let id = unsafe { SHGetIDListFromObject(item) }.map_err(hr)?;
    verify!(!id.is_null());
    Ok(ShellId(id))
}

fn mask(indices: &[usize]) -> AppResult<u8> {
    let mut set = 0;
    for &i in indices {
        verify!(i < fixed::FILES.len() && set & (1 << i) == 0);
        set |= 1 << i;
    }
    Ok(set)
}

impl Pair {
    fn fresh(dir: &Path, paths: &[PathBuf], area: &str) -> AppResult<(Vec<File>, Vec<File>)> {
        let base = crate::fixture::target()?.join(area).join("popup");
        let prefix = format!("Pair-{}-", std::process::id());
        let stamp = dir
            .file_name()
            .and_then(|v| v.to_str())
            .and_then(|v| v.strip_prefix(&prefix));
        verify!(
            dir.parent() == Some(base.as_path())
                && stamp.is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        );
        let chain = fixed::chain(dir).map_err(|_| "无法固定实验目录")?;
        let mut files = Vec::new();
        for (path, (_, bytes)) in paths.iter().zip(fixed::FILES) {
            let mut f = fixed::read_lease(path).map_err(|_| "无法固定实验文件")?;
            let mut data = Vec::new();
            (&mut f)
                .take(bytes.len() as u64 + 1)
                .read_to_end(&mut data)
                .map_err(|_| "实验文件不可读")?;
            verify!(data == bytes);
            files.push(f);
        }
        Ok((chain, files))
    }

    pub fn open(dir: &Path, paths: &[PathBuf], experiment: Experiment) -> AppResult<Self> {
        verify!(
            paths
                .iter()
                .eq(fixed::FILES.map(|(name, _)| dir.join(name)).iter())
        );
        let (chain, files) = match experiment {
            Experiment::Source => Self::fresh(dir, paths, "shell-view-20261212")?,
            Experiment::Owner => Self::fresh(dir, paths, "shell-owner-20261212")?,
            Experiment::Services => Self::fresh(dir, paths, "shell-services-20261212")?,
        };
        let id = |p: &Path| Pidl::new(p.as_os_str()).map_err(|_| "无法绑定夹具 PIDL".to_string());
        let pair = Self {
            root: id(dir)?,
            dir: dir.to_owned(),
            children: paths.iter().map(|p| id(p)).collect::<AppResult<_>>()?,
            files,
            chain,
        };
        pair.validate()?;
        Ok(pair)
    }

    pub fn validate(&self) -> AppResult<()> {
        for d in &self.chain {
            fixed::info(d, true).map_err(|_| "夹具路径失效")?;
        }
        for f in &self.files {
            fixed::info(f, false).map_err(|_| "夹具文件失效")?;
        }
        let entries = self.dir.read_dir().map_err(|_| "夹具目录不可读")?;
        let mut count = 0;
        for entry in entries {
            let e = entry.map_err(|_| "夹具项不可读")?;
            verify!(fixed::FILES.iter().any(|&(name, _)| name == e.file_name()));
            count += 1;
        }
        verify!(count == fixed::FILES.len());
        Ok(())
    }

    pub fn is_root(&self, p: *const ITEMIDLIST) -> bool {
        !p.is_null() && unsafe { ILIsEqual(self.root.ptr(), p) }.as_bool()
    }

    pub fn folder(&self, view: &IFolderView2) -> AppResult<()> {
        let folder: IPersistFolder2 = unsafe { view.GetFolder() }.map_err(hr)?;
        let id = ShellId(unsafe { folder.GetCurFolder() }.map_err(hr)?);
        verify!(self.is_root(id.0));
        Ok(())
    }

    fn index(&self, item: &IShellItem) -> AppResult<usize> {
        let id = pidl(item)?;
        self.children
            .iter()
            .position(|p| unsafe { ILIsEqual(p.ptr(), id.0) }.as_bool())
            .ok_or_else(|| "视图含非夹具项".into())
    }

    pub fn all(&self, folder: &IFolderView2) -> AppResult<()> {
        let n = unsafe { folder.ItemCount(SVGIO_ALLVIEW) }.map_err(hr)?;
        verify!(n == self.children.len() as i32);
        let mut ids = Vec::new();
        for i in 0..n {
            ids.push(self.index(&unsafe { folder.GetItem(i) }.map_err(hr)?)?);
        }
        verify!(mask(&ids)? == mask(&[0, 1])?);
        Ok(())
    }

    pub fn check_array(&self, items: &IShellItemArray, expected: &[usize]) -> AppResult<()> {
        let count = unsafe { items.GetCount() }.map_err(hr)?;
        verify!(count as usize == expected.len() && count <= 2);
        let mut ids = Vec::new();
        for i in 0..count {
            ids.push(self.index(&unsafe { items.GetItemAt(i) }.map_err(hr)?)?);
        }
        verify!(mask(&ids)? == mask(expected)?);
        Ok(())
    }

    pub fn select(&self, view: &IShellView, indices: &[usize]) -> AppResult<()> {
        let wanted = mask(indices)?;
        // The hosted view rejects a null PIDL with E_INVALIDARG. Set every
        // verified child explicitly, including both deselections on clear.
        for (i, child) in self.children.iter().enumerate() {
            let select = wanted & (1 << i) != 0;
            let flag = if select { SVSI_SELECT } else { SVSI_DESELECT };
            let id = unsafe { ILFindLastID(child.ptr()) };
            verify!(!id.is_null());
            unsafe { view.SelectItem(id, (flag.0 | SVSI_NOTAKEFOCUS.0) as u32) }.map_err(|e| {
                format!(
                    "IShellView.SelectItem(child={i},select={select}): {}",
                    hr(e)
                )
            })?;
        }
        Ok(())
    }

    // The adjacent open-source implementation asks for an array directly.
    // A failed QI is a finding, not a substitute for GetCurFolder above.
    fn folder_array(&self, folder: &IFolderView2) -> AppResult<()> {
        let mut array = ptr::null_mut();
        let result = unsafe {
            (folder.vtable().base__.GetFolder)(folder.as_raw(), &IShellItemArray::IID, &mut array)
        };
        let mut item_hr = "null".to_string();
        let mut matches = "null".to_string();
        if result.is_ok() && !array.is_null() {
            let items = unsafe { IShellItemArray::from_raw(array) };
            let mut item = ptr::null_mut();
            let got = unsafe { (items.vtable().GetItemAt)(items.as_raw(), 0, &mut item) };
            item_hr = format!("\"0x{:08x}\"", got.0);
            if got.is_ok() && !item.is_null() {
                let item = unsafe { IShellItem::from_raw(item) };
                matches = self.is_root(pidl(&item)?.0).to_string();
            }
        }
        println!(
            r#"{{"IPersistFolder2_match":true,"folder_array_hr":"0x{:08x}","item0_hr":{item_hr},"item0_match":{matches}}}"#,
            result.0
        );
        verify!(matches != "false");
        Ok(())
    }

    fn selected_array(&self, folder: &IFolderView2, ids: &[usize]) -> AppResult<(HRESULT, bool)> {
        let mut ptr = ptr::null_mut();
        let result =
            unsafe { (folder.vtable().GetSelection)(folder.as_raw(), false.into(), &mut ptr) };
        // The current view has already proved its folder, both children and
        // selected count. Report this exact failure, never as S_FALSE.
        if ids.is_empty() && result == NOT_FOUND && ptr.is_null() {
            return Ok((result, false));
        }
        result
            .ok()
            .map_err(|e| format!("IFolderView2.GetSelection(FALSE): {}", hr(e)))?;
        if !ptr.is_null() {
            let items = unsafe { IShellItemArray::from_raw(ptr) };
            self.check_array(&items, ids)?;
        } else {
            verify!(ids.is_empty() && result == S_FALSE);
        }
        verify!(result == S_OK || (result == S_FALSE && ids.is_empty()));
        Ok((result, !ptr.is_null()))
    }

    fn implied_folder(&self, folder: &IFolderView2) -> AppResult<()> {
        let mut ptr = ptr::null_mut();
        let result =
            unsafe { (folder.vtable().GetSelection)(folder.as_raw(), true.into(), &mut ptr) };
        result
            .ok()
            .map_err(|e| format!("IFolderView2.GetSelection(TRUE): {}", hr(e)))?;
        verify!(!ptr.is_null());
        let items = unsafe { IShellItemArray::from_raw(ptr) };
        verify!(result == S_OK && unsafe { items.GetCount() }.map_err(hr)? == 1);
        let item = unsafe { items.GetItemAt(0) }.map_err(hr)?;
        verify!(self.is_root(pidl(&item)?.0));
        Ok(())
    }

    fn selection_object(&self, view: &IShellView, ids: &[usize]) -> AppResult<(HRESULT, bool)> {
        let mut ptr = ptr::null_mut();
        let result = unsafe {
            (view.vtable().GetItemObject)(
                view.as_raw(),
                SVGIO_SELECTION.0 as u32,
                &IDataObject::IID,
                &mut ptr,
            )
        };
        if result.is_ok() && !ptr.is_null() {
            let data = unsafe { IDataObject::from_raw(ptr) };
            verify!(result == S_OK);
            let items = unsafe { SHCreateShellItemArrayFromDataObject(&data) }
                .map_err(|e| format!("SHCreateShellItemArrayFromDataObject: {}", hr(e)))?;
            self.check_array(&items, ids)?;
        } else if !ids.is_empty() || !ptr.is_null() || (result != NOT_FOUND && result != S_FALSE) {
            return Err(format!(
                "SVGIO_SELECTION 数据对象不可核验：0x{:08x}，指针为空={}",
                result.0,
                ptr.is_null()
            ));
        }
        Ok((result, result.is_ok() && !ptr.is_null()))
    }

    pub fn selection(
        &self,
        view: &IShellView,
        folder: &IFolderView2,
        ids: &[usize],
        report: bool,
    ) -> AppResult<()> {
        mask(ids)?;
        let count = unsafe { folder.ItemCount(SVGIO_SELECTION) }
            .map_err(|e| format!("IFolderView.ItemCount(selection): {}", hr(e)))?;
        verify!(count == ids.len() as i32);
        if report {
            self.folder_array(folder)?;
        }
        let (array_hr, array) = self.selected_array(folder, ids)?;
        if report {
            println!(
                r#"{{"all_view_pidl_set":[0,1],"selected":{ids:?},"view_count":{count},"get_selection_false_hr":"0x{:08x}","selection_array_returned":{array}}}"#,
                array_hr.0
            );
        }
        if ids.is_empty() {
            self.implied_folder(folder)?;
            if report {
                println!(
                    r#"{{"get_selection_true_hr":"0x00000000","sole_item_matches_root":true}}"#
                );
            }
        }
        let (data_hr, data) = self.selection_object(view, ids)?;
        if report {
            println!(
                r#"{{"selection_data_hr":"0x{:08x}","selection_data_returned":{data},"checked":"PIDL_set"}}"#,
                data_hr.0
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::mask;

    #[test]
    fn selection_is_an_exact_set() {
        assert_eq!(mask(&[]), Ok(0));
        assert_eq!(mask(&[0, 1]), mask(&[1, 0]));
        assert_ne!(mask(&[0]), mask(&[1]));
        assert!(mask(&[0, 0]).is_err());
        assert!(mask(&[2]).is_err());
        assert!(mask(&[usize::MAX]).is_err());
    }
}
