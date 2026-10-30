//! WM_NOTIFY payloads are borrowed only during their synchronous native callback.
use super::*;
use windows_sys::Win32::UI::Controls::*;

pub(super) struct Navigation {
    pub tree: HWND,
    leaves: [HTREEITEM; 7],
}
impl Navigation {
    pub fn create(window: &Window<'_>) -> AppResult<Self> {
        let tree = window.control(
            "SysTreeView32",
            "",
            WS_TABSTOP | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT | TVS_SHOWSELALWAYS,
            50,
            [18, 58, 150, 338],
        )?;
        let insert =
            |parent: HTREEITEM, label: &str, page: Option<SettingsPage>| -> AppResult<HTREEITEM> {
                let mut label = wide(label);
                let mut item: TVINSERTSTRUCTW = unsafe { zeroed() };
                item.hParent = parent;
                item.hInsertAfter = TVI_LAST;
                item.Anonymous.item = TVITEMW {
                    mask: TVIF_TEXT | TVIF_PARAM,
                    pszText: label.as_mut_ptr(),
                    lParam: page.map_or(0, |p| p.index() + 1) as isize,
                    ..Default::default()
                };
                let handle =
                    unsafe { SendMessageW(tree, TVM_INSERTITEMW, 0, &item as *const _ as isize) };
                if handle == 0 {
                    return Err("无法创建设置目录".into());
                }
                Ok(handle)
            };
        let mut leaves = [0; 7];
        leaves[0] = insert(TVI_ROOT, "常规", Some(SettingsPage::General))?;
        let display = insert(TVI_ROOT, "盒子", None)?;
        leaves[1] = insert(display, "动画", Some(SettingsPage::Animation))?;
        leaves[4] = insert(display, "显示顺序", Some(SettingsPage::Layers))?;
        leaves[5] = insert(display, "Dock", Some(SettingsPage::Dock))?;
        leaves[6] = insert(display, "外观", Some(SettingsPage::Appearance))?;
        let runtime = insert(TVI_ROOT, "运行", None)?;
        leaves[2] = insert(runtime, "快捷键", Some(SettingsPage::Shortcuts))?;
        leaves[3] = insert(runtime, "开机启动", Some(SettingsPage::Startup))?;
        unsafe {
            SendMessageW(tree, TVM_EXPAND, TVE_EXPAND as usize, display);
            SendMessageW(tree, TVM_EXPAND, TVE_EXPAND as usize, runtime);
        }
        Ok(Self { tree, leaves })
    }
    pub fn select(&self, page: SettingsPage) {
        unsafe {
            SendMessageW(
                self.tree,
                TVM_SELECTITEM,
                TVGN_CARET as usize,
                self.leaves[page.index()],
            );
        }
    }
    pub unsafe fn changed(&self, notification: LPARAM) -> Option<SettingsPage> {
        if notification == 0 {
            return None;
        }
        let header = unsafe { &*(notification as *const NMHDR) };
        if header.hwndFrom != self.tree || header.code != TVN_SELCHANGEDW {
            return None;
        }
        let note = unsafe { &*(notification as *const NMTREEVIEWW) };
        SettingsPage::ALL
            .get(note.itemNew.lParam.checked_sub(1)? as usize)
            .copied()
    }
}
