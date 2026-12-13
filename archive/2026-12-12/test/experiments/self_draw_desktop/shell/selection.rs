//! A mixed-parent selection is not a folder's child PIDL array.
use super::*;
use std::{cell::RefCell, rc::Rc};
use windows::{
    Win32::{
        Foundation::{E_ABORT, GlobalFree, S_OK},
        System::{
            DataExchange::RegisterClipboardFormatW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            SystemServices::{
                SFGAO_CANDELETE, SFGAO_FILESYSTEM, SFGAO_HASPROPSHEET, SFGAO_VALIDATE,
            },
        },
    },
    core::{HRESULT, IUnknown, Ref, implement, w},
};

pub(crate) enum Verb {
    Delete,
    Properties,
}

pub(crate) enum DeleteOutcome {
    Completed,
    Cancelled,
}

pub(crate) struct AcrossFolders {
    ids: Vec<Pidl>,
    items: IShellItemArray,
    delete_sources: Option<Vec<FileWitness>>,
}

pub(super) fn bind(window: HWND, items: &[IShellItem]) -> Result<MenuContext> {
    if items.len() < 2 {
        return Err("多选菜单需要全部选定项目".into());
    }
    let ids = items.iter().map(absolute).collect::<Result<Vec<_>>>()?;
    let parents = ids
        .iter()
        .map(|id| {
            let parent = Pidl(unsafe { ILClone(id.0) });
            if parent.0.is_null() || !unsafe { ILRemoveLastID(Some(parent.0)) }.as_bool() {
                return Err("无法确定选定项目的 Shell 父目录".into());
            }
            Ok(parent)
        })
        .collect::<Result<Vec<_>>>()?;
    if parents.iter().all(|pidl| same_id(pidl, &parents[0])) {
        // The parent and all the last elements have the exact relationship
        // required by IShellFolder::GetUIObjectOf, including virtual items.
        let parent = unsafe { SHBindToParent::<IShellFolder>(ids[0].0, None)? };
        let children: Vec<_> = ids
            .iter()
            .map(|pidl| unsafe { ILFindLastID(pidl.0) }.cast_const())
            .collect();
        if !children.iter().all(|&id| single_child(id)) {
            return Err("选定项目的 Shell 子标识无效".into());
        }
        return Ok(MenuContext::Native(unsafe {
            parent.GetUIObjectOf(window, &children, None)?
        }));
    }
    let mut unique = std::collections::BTreeSet::new();
    if !ids.iter().all(|id| unique.insert(id_bytes(id))) {
        return Err("不能向 Windows 提交重复的源项目".into());
    }
    let raw: Vec<_> = ids.iter().map(|id| id.0.cast_const()).collect();
    let items = unsafe { SHCreateShellItemArrayFromIDLists(&raw)? };
    verify(&items, &ids)?;
    Ok(MenuContext::AcrossFolders(AcrossFolders {
        ids,
        items,
        delete_sources: None,
    }))
}

fn absolute(item: &IShellItem) -> Result<Pidl> {
    let pidl = Pidl(unsafe { SHGetIDListFromObject(item)? });
    if pidl.0.is_null() {
        return Err("Shell 未返回选定项目的标识".into());
    }
    Ok(pidl)
}

fn same_id(a: &Pidl, b: &Pidl) -> bool {
    unsafe { ILIsEqual(a.0, b.0) }.as_bool()
}

fn id_bytes(id: &Pidl) -> &[u8] {
    unsafe { std::slice::from_raw_parts(id.0.cast(), ILGetSize(Some(id.0)) as usize) }
}

fn file_path(item: &IShellItem) -> Option<PathBuf> {
    let name = ShellText(unsafe { item.GetDisplayName(SIGDN_FILESYSPATH).ok()? });
    if name.0.is_null() {
        return None;
    }
    Some(PathBuf::from(OsString::from_wide(unsafe {
        name.0.as_wide()
    })))
}

#[derive(Clone)]
struct FileWitness {
    path: PathBuf,
    key: organizer::ItemId,
}

impl FileWitness {
    fn still_matches(&self) -> bool {
        // Reject remote drives, recall placeholders and reparse points along
        // the path before opening the selected entry without following it.
        local_metadata(&self.path).is_some()
            && crate::host::observe_file(&self.path).is_some_and(|current| current.key == self.key)
    }
}

fn verify(items: &IShellItemArray, expected: &[Pidl]) -> Result<()> {
    if unsafe { items.GetCount()? } as usize != expected.len() {
        return Err("Windows 未返回完整的选定项目".into());
    }
    for (i, pidl) in expected.iter().enumerate() {
        let item = unsafe { items.GetItemAt(i as u32)? };
        if !same_id(&absolute(&item)?, pidl) {
            return Err("Windows 返回的项目与选择不符".into());
        }
    }
    Ok(())
}

fn put_bytes(data: &IDataObject, format: u32, bytes: &[u8]) -> Result<()> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let dst = GlobalLock(memory);
        if dst.is_null() {
            let err = std::io::Error::last_os_error();
            let _ = GlobalFree(Some(memory));
            return Err(err.into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast(), bytes.len());
        let _ = GlobalUnlock(memory);
        let format = FORMATETC {
            cfFormat: format as u16,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        };
        if let Err(err) = data.SetData(&format, &medium, true) {
            let _ = GlobalFree(Some(memory));
            return Err(err.into());
        }
    }
    Ok(())
}

impl AcrossFolders {
    pub(crate) fn clipboard(&self, cut: bool) -> Result<()> {
        let data = self.clipboard_data(cut)?;
        Ok(unsafe { windows::Win32::System::Ole::OleSetClipboard(&data)? })
    }

    fn clipboard_data(&self, cut: bool) -> Result<IDataObject> {
        use windows::Win32::System::{
            Ole::{DROPEFFECT_COPY, DROPEFFECT_MOVE},
            SystemServices::{SFGAO_CANCOPY, SFGAO_CANMOVE},
        };
        let needed = if cut { SFGAO_CANMOVE } else { SFGAO_CANCOPY };
        unsafe {
            if !self
                .items
                .GetAttributes(SIATTRIBFLAGS_AND, needed)?
                .contains(needed)
            {
                return Err("并非所有选定项目都支持此操作".into());
            }
            let data: IDataObject = self.items.BindToHandler(None, &BHID_DataObject)?;
            let actual = SHCreateShellItemArrayFromDataObject(&data)?;
            verify(&actual, &self.ids)?;
            let format = RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT);
            if format == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let effect = if cut {
                DROPEFFECT_MOVE
            } else {
                DROPEFFECT_COPY
            };
            put_bytes(&data, format, &effect.0.to_le_bytes())?;
            Ok(data)
        }
    }

    pub(crate) fn set_delete_sources<'a>(
        &mut self,
        keys: impl Iterator<Item = Option<(&'a Path, &'a organizer::ItemId)>>,
    ) {
        // These keys describe the already displayed rows. Sampling a new key
        // when opening the menu can accidentally authorize a replacement.
        let supplied = keys.collect::<Option<Vec<_>>>();
        self.delete_sources = supplied
            .filter(|keys| keys.len() == self.ids.len())
            .and_then(|keys| {
                keys.into_iter()
                    .enumerate()
                    .map(|(i, (path, key))| {
                        let item = unsafe { self.items.GetItemAt(i as u32).ok()? };
                        let exact = file_path(&item)?;
                        (exact == path).then(|| FileWitness {
                            path: exact,
                            key: key.clone(),
                        })
                    })
                    .collect()
            });
    }

    fn deletion_preflight(&self) -> Result<&[FileWitness]> {
        verify(&self.items, &self.ids)?;
        let sources = self
            .delete_sources
            .as_deref()
            .ok_or("无法确认全部选定来源；未执行 Windows 操作")?;
        if !sources.iter().all(FileWitness::still_matches) {
            return Err("所选来源已移走或更换；未执行 Windows 操作".into());
        }
        // SFGAO_VALIDATE verifies the objects at their original Shell
        // identities, not a shortcut target or an inferred filename.
        let attrs = SFGAO_CANDELETE | SFGAO_VALIDATE;
        if !(0..self.ids.len() as u32).all(|i| {
            unsafe {
                self.items
                    .GetItemAt(i)
                    .and_then(|item| item.GetAttributes(attrs))
            }
            .is_ok_and(|flags| flags.contains(SFGAO_CANDELETE))
        }) {
            return Err("所选项目已变更，或并非全部可由 Windows 删除".into());
        }
        Ok(sources)
    }

    pub(crate) fn delete(&self, window: HWND) -> Result<DeleteOutcome> {
        let sources = self.deletion_preflight()?;
        let progress = Rc::new(RefCell::new(DeleteProgress {
            ids: self
                .ids
                .iter()
                .map(|id| Pidl(unsafe { ILClone(id.0) }))
                .collect(),
            completed: vec![false; self.ids.len()],
            failure: None,
            unsafe_source: false,
            sources: sources.to_vec(),
        }));
        if progress.borrow().ids.iter().any(|id| id.0.is_null()) {
            return Err("无法跟踪完整的 Windows 删除操作".into());
        }
        let sink: IFileOperationProgressSink = DeleteSink(progress.clone()).into();
        let op: IFileOperation =
            unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)? };
        let selection: IUnknown = self.items.cast()?;
        let (perform, aborted) = unsafe {
            op.SetOwnerWindow(window)?;
            // User-invoked native deletion; never suppress confirmation, UAC,
            // permanent-deletion warnings, or Shell error UI.
            op.SetOperationFlags(
                FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE,
            )?;
            op.DeleteItems(&selection)?;
            let cookie = op.Advise(&sink)?;
            let result = op.PerformOperations();
            let aborted = op.GetAnyOperationsAborted().map(|b| b.as_bool());
            let _ = op.Unadvise(cookie);
            (result, aborted)
        };
        let progress = progress.borrow();
        let completed = progress.completed.iter().filter(|&&value| value).count();
        let total = self.ids.len();
        if progress.unsafe_source {
            return Err(format!(
                "选定来源在删除过程中已变更。Windows 确认删除 {completed}/{total} 项；其余已停止"
            )
            .into());
        }
        if completed == total
            && perform.is_ok()
            && matches!(aborted, Ok(false))
            && progress.failure.is_none()
        {
            Ok(DeleteOutcome::Completed)
        } else if completed == 0
            && progress.failure.is_none()
            && (perform.as_ref().is_err_and(|err| operation_cancelled(err))
                || (perform.is_ok() && matches!(aborted, Ok(true))))
        {
            Ok(DeleteOutcome::Cancelled)
        } else {
            let detail = progress
                .failure
                .map(windows::core::Error::from_hresult)
                .or_else(|| perform.err())
                .or_else(|| aborted.err());
            Err(match detail {
                Some(err) => format!("Windows 确认删除 {completed}/{total} 项：{err}"),
                None => format!("Windows 确认删除 {completed}/{total} 项"),
            }
            .into())
        }
    }

    fn properties_data(&self) -> Result<IDataObject> {
        let attrs = SFGAO_FILESYSTEM | SFGAO_HASPROPSHEET;
        if !unsafe { self.items.GetAttributes(SIATTRIBFLAGS_AND, attrs)? }.contains(attrs) {
            return Err("所选项目没有可合并的 Windows 属性".into());
        }
        // Shell Clipboard Formats documents a CIDA with the empty Desktop
        // parent and identifiers relative to it. Unlike GetUIObjectOf, this
        // transport can carry full-depth identifiers. It is private data only.
        let data: IDataObject = unsafe { SHCreateDataObject(None, None, None)? };
        let format = unsafe { RegisterClipboardFormatW(CFSTR_SHELLIDLIST) };
        if format == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let header = (self.ids.len() + 2)
            .checked_mul(4)
            .ok_or("Shell 选择过大")?;
        let mut bytes = vec![0_u8; header];
        bytes[..4].copy_from_slice(&u32::try_from(self.ids.len())?.to_le_bytes());
        bytes[4..8].copy_from_slice(&u32::try_from(header)?.to_le_bytes());
        bytes.extend([0, 0]);
        for (i, pidl) in self.ids.iter().enumerate() {
            let offset = u32::try_from(bytes.len())?;
            bytes[8 + i * 4..12 + i * 4].copy_from_slice(&offset.to_le_bytes());
            bytes.extend_from_slice(id_bytes(pidl));
        }
        unsafe {
            put_bytes(&data, format, &bytes)?;
            let recovered: IShellItemArray = SHCreateShellItemArrayFromDataObject(&data)?;
            verify(&recovered, &self.ids)?;
        }
        Ok(data)
    }

    pub(crate) fn properties(&self) -> Result<()> {
        let data = self.properties_data()?;
        unsafe { SHMultiFileProperties(&data, 0)? };
        Ok(())
    }

    pub(super) fn show(
        &self,
        window: HWND,
        at: POINT,
        app: &[AppMenuItem<'_>],
    ) -> Result<MenuChoice> {
        const DELETE: u32 = FIRST_COMMAND;
        const PROPERTIES: u32 = FIRST_COMMAND + 1;
        if app.len() > MAX_APP_COMMANDS {
            return Err("应用菜单命令过多".into());
        }
        unsafe {
            let menu = Menu(CreatePopupMenu()?);
            if self.deletion_preflight().is_ok() {
                AppendMenuW(menu.0, MF_STRING, DELETE as usize, w!("删除"))?;
            }
            if self.properties_data().is_ok() {
                AppendMenuW(menu.0, MF_STRING, PROPERTIES as usize, w!("属性"))?;
            }
            append_app_commands(menu.0, app)?;
            if GetMenuItemCount(Some(menu.0)) == 0 {
                return Ok(MenuChoice::Blocked);
            }
            let _ = SetForegroundWindow(window);
            let choice = TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                at.x,
                at.y,
                None,
                window,
                None,
            )
            .0 as u32;
            if choice == 0 {
                return Ok(MenuChoice::Dismissed);
            }
            if !IsWindow(Some(window)).as_bool() || !enabled_leaf(menu.0, choice, 0) {
                return Ok(MenuChoice::Blocked);
            }
            Ok(match choice {
                DELETE => MenuChoice::AcrossFolders(Verb::Delete),
                PROPERTIES => MenuChoice::AcrossFolders(Verb::Properties),
                _ => choice
                    .checked_sub(FIRST_APP_COMMAND)
                    .and_then(|index| app.get(index as usize))
                    .filter(|action| action.enabled)
                    .map_or(MenuChoice::Blocked, |action| MenuChoice::App(action.id)),
            })
        }
    }
}

struct DeleteProgress {
    ids: Vec<Pidl>,
    completed: Vec<bool>,
    failure: Option<HRESULT>,
    unsafe_source: bool,
    sources: Vec<FileWitness>,
}

impl DeleteProgress {
    fn will_delete(&mut self, item: Option<&IShellItem>) -> bool {
        let still_safe = !self.unsafe_source
            && item.is_some_and(|item| {
                let Ok(id) = absolute(item) else {
                    return false;
                };
                self.ids
                    .iter()
                    .position(|expected| same_id(expected, &id))
                    .is_some_and(|i| {
                        let source = &self.sources[i];
                        file_path(item).is_some_and(|path| path == source.path)
                            && source.still_matches()
                    })
            });
        self.unsafe_source |= !still_safe;
        still_safe
    }
    fn note_failure(&mut self, status: HRESULT) {
        if status.is_err() && !operation_cancelled(&windows::core::Error::from_hresult(status)) {
            self.failure.get_or_insert(status);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::windows::process::CommandExt};

    #[test]
    fn mixed_menu_binds_exact_link_source_and_refuses_replacement_before_delete() -> Result<()> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        let _com = Com;
        let temp = std::env::temp_dir().join(format!(
            "desktop-drawing-exact-selection-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let a = temp.join("left").join("original.txt");
        let b = temp.join("left").join("unselected shortcut target.txt");
        let link = temp.join("right").join("Source.lnk");
        fs::create_dir_all(a.parent().unwrap())?;
        fs::create_dir_all(link.parent().unwrap())?;
        fs::write(&a, "original")?;
        fs::write(&b, "link target must not be treated as selected")?;
        unsafe {
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shortcut.SetPath(PCWSTR(wide(&b).as_ptr()))?;
            shortcut
                .cast::<IPersistFile>()?
                .Save(PCWSTR(wide(&link).as_ptr()), true)?;
        }
        let from_a = item(&a)?;
        let from_b = item(&b)?;
        let from_link = item(&link)?;
        assert!(matches!(
            bind(HWND::default(), &[from_a.clone(), from_b.clone()])?,
            MenuContext::Native(_)
        ));
        assert!(!single_child(absolute(&from_a)?.0));
        let MenuContext::AcrossFolders(mut mixed) =
            bind(HWND::default(), &[from_a.clone(), from_link.clone()])?
        else {
            panic!("different real parents must not be sent to GetUIObjectOf");
        };
        for cut in [false, true] {
            let data = mixed.clipboard_data(cut)?;
            let decoded = unsafe { SHCreateShellItemArrayFromDataObject(&data)? };
            verify(&decoded, &mixed.ids)?;
            assert_eq!(unsafe { decoded.GetCount()? }, 2);
        }
        let a_key = crate::host::observe_file(&a).unwrap().key;
        let link_key = crate::host::observe_file(&link).unwrap().key;
        // With no witness on one displayed row, native properties still
        // see all objects, but no part of the selection can be deleted.
        mixed.set_delete_sources([Some((a.as_path(), &a_key)), None].into_iter());
        assert!(mixed.deletion_preflight().is_err());
        assert!(mixed.delete(HWND::default()).is_err());
        assert_eq!(fs::read_to_string(&a)?, "original");
        let data = mixed.properties_data()?;
        let roundtrip: IShellItemArray = unsafe { SHCreateShellItemArrayFromDataObject(&data)? };
        assert_eq!(unsafe { roundtrip.GetCount()? }, 2);
        let read_path = |index| -> Result<PathBuf> {
            let item = unsafe { roundtrip.GetItemAt(index)? };
            let name = ShellText(unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? });
            Ok(PathBuf::from(OsString::from_wide(unsafe {
                name.0.as_wide()
            })))
        };
        assert_eq!(read_path(0)?, a);
        assert_eq!(read_path(1)?, link);
        assert!(!same_id(&absolute(&from_b)?, &mixed.ids[1]));
        mixed.set_delete_sources(
            [
                Some((a.as_path(), &a_key)),
                Some((link.as_path(), &link_key)),
            ]
            .into_iter(),
        );
        let sources = mixed.deletion_preflight()?.to_vec();
        let progress = Rc::new(RefCell::new(DeleteProgress {
            ids: vec![absolute(&from_a)?, absolute(&from_link)?],
            completed: vec![false; 2],
            failure: None,
            unsafe_source: false,
            sources,
        }));
        let sink: IFileOperationProgressSink = DeleteSink(progress.clone()).into();
        // The first callback can be valid while the second source changes.
        unsafe {
            sink.PreDeleteItem(0, &from_link)?;
        }
        let moved = a.with_extension("moved");
        fs::rename(&a, &moved)?;
        fs::write(&a, "replacement")?;
        assert!(unsafe { sink.PreDeleteItem(0, &from_a) }.is_err());
        assert!(unsafe { sink.PreDeleteItem(0, &from_link) }.is_err());
        assert!(progress.borrow().unsafe_source);

        // Open a new menu after the replacement while the displayed row is
        // still bound to the old identity. A fresh PIDL cannot authorize it.
        let MenuContext::AcrossFolders(mut stale_row) =
            bind(HWND::default(), &[item(&a)?, from_link.clone()])?
        else {
            unreachable!()
        };
        stale_row.set_delete_sources(
            [
                Some((a.as_path(), &a_key)),
                Some((link.as_path(), &link_key)),
            ]
            .into_iter(),
        );
        assert!(stale_row.deletion_preflight().is_err());
        let error = stale_row
            .delete(HWND::default())
            .err()
            .expect("no native deletion of a stale selection");
        assert!(error.to_string().contains("未执行 Windows 操作"));
        assert_eq!(fs::read_to_string(&a)?, "replacement");
        assert_eq!(fs::read_to_string(&moved)?, "original");
        assert!(link.try_exists()?);
        assert_eq!(
            fs::read_to_string(&b)?,
            "link target must not be treated as selected"
        );

        // Even matching the target's file key must not authorize a source
        // reached through a reparse parent. Use a private junction only.
        let real = temp.join("target");
        let junction = temp.join("junction");
        fs::create_dir(&real)?;
        let payload = real.join("through-junction.txt");
        fs::write(&payload, "reparse target unchanged")?;
        if std::os::windows::fs::symlink_dir(&real, &junction).is_err() {
            let cmd = PathBuf::from(std::env::var_os("SystemRoot").ok_or("missing SystemRoot")?)
                .join("System32/cmd.exe");
            let output = std::process::Command::new(cmd)
                .args(["/D", "/C", "mklink", "/J"])
                .arg(&junction)
                .arg(&real)
                .creation_flags(0x08000000)
                .output()?;
            assert!(output.status.success(), "isolated junction fixture failed");
        }
        let through_junction = junction.join(payload.file_name().unwrap());
        let key = crate::host::observe_file(&payload).unwrap().key;
        let MenuContext::AcrossFolders(mut unsafe_group) =
            bind(HWND::default(), &[from_link, item(&through_junction)?])?
        else {
            unreachable!()
        };
        unsafe_group.set_delete_sources(
            [
                Some((link.as_path(), &link_key)),
                Some((through_junction.as_path(), &key)),
            ]
            .into_iter(),
        );
        assert!(unsafe_group.deletion_preflight().is_err());
        assert!(unsafe_group.delete(HWND::default()).is_err());
        assert!(link.try_exists()?);
        assert_eq!(fs::read_to_string(&payload)?, "reparse target unchanged");
        fs::remove_dir(&junction)?; // Remove the link; never its target.
        Ok(())
    }
}

#[implement(IFileOperationProgressSink)]
struct DeleteSink(Rc<RefCell<DeleteProgress>>);

impl IFileOperationProgressSink_Impl for DeleteSink_Impl {
    fn PostDeleteItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        status: HRESULT,
        recycled: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.0.borrow_mut().note_failure(status);
        // The Shell also returns success-class codes for a skipped item. A
        // normal completed delete is S_OK; a recycled item is an explicit
        // completion witness from the Shell. Never count notification alone.
        if (status == S_OK || (status.is_ok() && !recycled.is_null()))
            && let Some(item) = item.as_ref()
            && let Ok(id) = absolute(item)
        {
            let mut progress = self.0.borrow_mut();
            if let Some(i) = progress
                .ids
                .iter()
                .position(|candidate| same_id(candidate, &id))
            {
                progress.completed[i] = true;
            }
        }
        Ok(())
    }

    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, status: HRESULT) -> windows::core::Result<()> {
        self.0.borrow_mut().note_failure(status);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, item: Ref<IShellItem>) -> windows::core::Result<()> {
        if self.0.borrow_mut().will_delete(item.as_ref()) {
            Ok(())
        } else {
            // A failing PreDeleteItem cancels this item and all remaining
            // operations; the caller reports any prior success exactly once.
            Err(windows::core::Error::from_hresult(E_ABORT))
        }
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}
