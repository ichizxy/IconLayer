//! A TreeView handle is valid only for the current editor projection.
use super::*;
use desktop_settings::tree::{Kind, Notice, Row, Tree};
use std::collections::BTreeMap;
use windows::core::PWSTR;

const VISIBLE: u32 = 2 << 12;
const HIDDEN: u32 = 1 << 12;
pub(super) const SEARCH_LIMIT: usize = 256;

#[derive(Default)]
pub(super) struct View {
    pub model: Tree,
    // Indexed by the row's LPARAM. Zero means filtered out.
    pub handles: Vec<isize>,
}

pub(super) fn row_text(row: &Row) -> Vec<u16> {
    // Keep glyph padding out of search and inline editing.
    let pad = if row.kind == Kind::Folder {
        "      "
    } else {
        "\u{2002}"
    };
    pad.encode_utf16()
        .chain(row.label.encode_utf16())
        .chain([0])
        .collect()
}

fn notice_text(note: Notice) -> String {
    let object = match note.scope {
        MenuScope::Multiple => "多选的项目",
        MenuScope::Other => "对应图标",
        scope => scope.label(),
    };
    if note.unknown != 0 {
        format!(
            "有 {} 个隐藏项待识别，请右键单击{object}并展开子菜单。",
            note.unknown
        )
    } else if note.empty {
        format!("未找到匹配项，可右键单击{object}并展开子菜单后再搜索。")
    } else {
        format!("右键单击{object}并展开子菜单，再打开设置可看到更多项。")
    }
}

fn toggled(change: &NMTVITEMCHANGE) -> bool {
    // During initialization the invisible tree root gains its first
    // state image too. Index 0 is a real entry, not a root sentinel.
    let mask = TVIS_STATEIMAGEMASK.0;
    change.uChanged & TVIF_STATE.0 != 0
        && matches!(
            (change.uStateOld & mask, change.uStateNew & mask),
            (VISIBLE, HIDDEN) | (HIDDEN, VISIBLE)
        )
}

impl Dialog {
    pub(super) unsafe fn tree_notify(&self, hdr: NMHDR, l: LPARAM) -> AppResult<LRESULT> {
        unsafe {
            match hdr.code {
                NM_CUSTOMDRAW => return Ok(self.draw_row(&mut *(l.0 as *mut NMTVCUSTOMDRAW))),
                TVN_ITEMCHANGINGW | TVN_ITEMCHANGINGA => {
                    return Ok(LRESULT(
                        self.blocked(&*(l.0 as *const NMTVITEMCHANGE)) as isize
                    ));
                }
                TVN_ITEMCHANGEDW | TVN_ITEMCHANGEDA => {
                    self.tree_changed(&*(l.0 as *const NMTVITEMCHANGE))?
                }
                TVN_SELCHANGEDW if !self.rebuilding.get() => self.update_actions(),
                TVN_BEGINDRAGW => {
                    self.begin_drag((*(l.0 as *const NMTREEVIEWW)).itemNew.hItem.0)?
                }
                TVN_BEGINLABELEDITW => {
                    let h = (*(l.0 as *const NMTVDISPINFOW)).item.hItem.0;
                    let allowed = self
                        .index(h)
                        .is_some_and(|i| self.view.borrow().model.rows()[i].kind == Kind::Folder);
                    return Ok(LRESULT((!allowed) as isize));
                }
                TVN_ENDLABELEDITW => self.end_rename(&(*(l.0 as *const NMTVDISPINFOW)).item)?,
                _ => {}
            }
        }
        Ok(LRESULT(0))
    }

    fn draw_row(&self, draw: &mut NMTVCUSTOMDRAW) -> LRESULT {
        let item = &draw.nmcd;
        if item.dwDrawStage == CDDS_PREPAINT {
            return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
        }
        let (folder, masked) = self
            .view
            .borrow()
            .model
            .rows()
            .get(item.lItemlParam.0 as usize)
            .map_or((false, false), |r| (r.kind == Kind::Folder, r.masked));
        let h = item.dwItemSpec as isize;
        if item.dwDrawStage == CDDS_ITEMPREPAINT {
            let mut flags = if folder {
                CDRF_NOTIFYPOSTPAINT
            } else {
                CDRF_DODEFAULT
            };
            if masked {
                draw.clrText = COLORREF(unsafe { GetSysColor(COLOR_GRAYTEXT) });
                flags |= CDRF_NEWFONT;
            }
            return LRESULT(flags as isize);
        }
        if folder
            && item.dwDrawStage == CDDS_ITEMPOSTPAINT
            && let Some(r) = drag::item_rect(item.hdr.hwndFrom, h)
        {
            self.look.borrow().folder(item, r, masked);
        }
        LRESULT(0)
    }

    pub(super) fn create_tree(&self) -> AppResult<()> {
        let tree = self.add(
            WC_TREEVIEW,
            TREE,
            WS_GROUP
                | WS_TABSTOP
                | WINDOW_STYLE(
                    TVS_HASBUTTONS
                        | TVS_LINESATROOT
                        | TVS_FULLROWSELECT
                        | TVS_NOHSCROLL
                        | TVS_EDITLABELS
                        | TVS_SHOWSELALWAYS,
                ),
        )?;
        unsafe {
            let _ = SetWindowTheme(tree, w!("Explorer"), None);
            // The checkbox state image list is created by the control only
            // after creation. It is owned by the caller, not the control.
            let style = GetWindowLongPtrW(tree, GWL_STYLE);
            SetWindowLongPtrW(tree, GWL_STYLE, style | TVS_CHECKBOXES as isize);
        }
        let flags = TVS_EX_DOUBLEBUFFER | TVS_EX_AUTOHSCROLL;
        send(tree, TVM_SETEXTENDEDSTYLE, flags as usize, flags as isize);
        Ok(())
    }

    pub(super) fn release_tree(&self) {
        let tree = child(self.hwnd, TREE);
        let old = send(tree, TVM_SETIMAGELIST, TVSIL_STATE as usize, 0);
        if old != 0 {
            unsafe {
                let _ = ImageList_Destroy(Some(HIMAGELIST(old as _)));
            }
        }
    }

    fn masked(&self, handle: isize) -> bool {
        self.index(handle)
            .is_some_and(|i| self.view.borrow().model.rows()[i].masked)
    }

    pub(super) fn blocked(&self, change: &NMTVITEMCHANGE) -> bool {
        if self.rebuilding.get() || !toggled(change) {
            return false;
        }
        self.masked(change.hItem.0)
    }

    pub(super) fn tree_changed(&self, change: &NMTVITEMCHANGE) -> AppResult<()> {
        if self.rebuilding.get() || !toggled(change) {
            return Ok(());
        }
        // Programmatic state changes need not respect TVIS_EX_DISABLED.
        // Reapply the inherited mask without changing a child's preference.
        if self.masked(change.hItem.0) {
            let reset = TVITEMW {
                mask: TVIF_STATE,
                hItem: change.hItem,
                stateMask: TVIS_STATEIMAGEMASK,
                state: TREE_VIEW_ITEM_STATE_FLAGS(HIDDEN),
                ..Default::default()
            };
            self.rebuilding.set(true);
            send(
                change.hdr.hwndFrom,
                TVM_SETITEMW,
                0,
                (&raw const reset) as isize,
            );
            self.rebuilding.set(false);
            return Ok(());
        }
        let scope = self.scope();
        let i = change.lParam.0 as usize;
        let key = {
            let view = self.view.borrow();
            let Some(row) = view.model.rows().get(i) else {
                return Ok(());
            };
            (scope, row.key.clone())
        };
        let shown = change.uStateNew & TVIS_STATEIMAGEMASK.0 == VISIBLE;
        if shown {
            self.draft.borrow_mut().hidden.remove(&key);
        } else {
            self.draft.borrow_mut().hidden.insert(key);
        }
        let changed = self.view.borrow_mut().model.set_hidden(i, !shown);
        self.rebuilding.set(true);
        let result = self.update_masks(change.hdr.hwndFrom, changed);
        self.rebuilding.set(false);
        result?;
        self.reset_enabled();
        Ok(())
    }

    // Update masks in place to retain keyboard focus and scroll.
    fn update_masks(&self, tree: HWND, changed: Vec<usize>) -> AppResult<()> {
        for i in changed {
            let item = {
                let view = self.view.borrow();
                let row = &view.model.rows()[i];
                TVITEMEXW {
                    hItem: HTREEITEM(view.handles[i]),
                    mask: TVIF_STATE | TVIF_STATEEX,
                    stateMask: TVIS_STATEIMAGEMASK.0,
                    state: if row.checked() { VISIBLE } else { HIDDEN },
                    uStateEx: if row.masked { TVIS_EX_DISABLED.0 } else { 0 },
                    ..Default::default()
                }
            };
            if send(tree, TVM_SETITEMW, 0, (&raw const item) as isize) == 0 {
                return Err("无法显示子菜单状态".into());
            }
        }
        Ok(())
    }

    fn reset_enabled(&self) {
        let any = !self.draft.borrow().hidden.is_empty();
        unsafe {
            let _ = EnableWindow(child(self.hwnd, RESET), any);
        }
    }

    pub(super) fn scope(&self) -> MenuScope {
        let selection = send(child(self.hwnd, SCOPE), CB_GETCURSEL, 0, 0) as usize;
        MenuScope::ALL
            .get(selection)
            .copied()
            .unwrap_or(MenuScope::Desktop)
    }

    pub(super) fn refresh_tree(&self) -> AppResult<()> {
        self.rebuild(None)
    }

    // A structural edit reveals its result even when the previous search
    // excluded the destination. Keep expanded native branches intact.
    pub(super) fn rebuild(&self, focus: Option<&str>) -> AppResult<()> {
        if !self.menus.get() || self.rebuilding.replace(true) {
            return Ok(());
        }
        self.cancel_drag();
        self.feedback.take();
        let tree = child(self.hwnd, TREE);
        let scope = self.scope();
        let mut expanded = BTreeMap::new();
        if focus.is_some() {
            let view = self.view.borrow();
            for (row, &handle) in view.model.rows().iter().zip(&view.handles) {
                if handle == 0 {
                    continue;
                }
                let bits = send(
                    tree,
                    TVM_GETITEMSTATE,
                    handle as usize,
                    TVIS_EXPANDED.0 as isize,
                );
                // A previously empty folder has no disclosure state yet.
                if send(tree, TVM_GETNEXTITEM, TVGN_CHILD as usize, handle) != 0 {
                    expanded.insert(row.key.clone(), (bits as u32 & TVIS_EXPANDED.0) != 0);
                }
            }
            drop(view);
            unsafe { SetWindowTextW(child(self.hwnd, SEARCH), w!("")) }.map_err(error)?;
        }
        let mut value = [0u16; SEARCH_LIMIT + 1];
        let n = unsafe { GetWindowTextW(child(self.hwnd, SEARCH), &mut value) };
        let query = String::from_utf16_lossy(&value[..n as usize]);
        let model = Tree::project(
            &self.directory,
            &self.draft.borrow(),
            scope,
            &query,
            &expanded,
        );
        send(tree, WM_SETREDRAW, 0, 0);
        send(tree, TVM_DELETEITEM, 0, TVI_ROOT.0);
        let handles = Self::insert(tree, model.rows())?;
        let selected = model
            .rows()
            .iter()
            .position(|r| focus == Some(&r.key))
            .map(|i| handles[i]);
        let empty = model.notice.is_some_and(|n| n.empty);
        self.view.replace(View { model, handles });
        send(tree, WM_SETREDRAW, 1, 0);
        self.layout_tree()?;
        self.rebuilding.set(false);
        if focus.is_some() && !empty {
            unsafe {
                let _ = SetFocus(Some(tree));
            }
            if let Some(h) = selected {
                send(tree, TVM_SELECTITEM, TVGN_CARET as usize, h);
                send(tree, TVM_ENSUREVISIBLE, 0, h);
            }
        }
        self.update_actions();
        self.reset_enabled();
        invalidate(tree);
        invalidate(self.hwnd);
        Ok(())
    }

    pub(super) fn layout_tree(&self) -> AppResult<()> {
        let layout = self.look.borrow().layout;
        let note = self.view.borrow().model.notice;
        let text = self
            .feedback
            .borrow()
            .clone()
            .or_else(|| note.map(notice_text));
        let empty = note.is_some_and(|n| n.empty);
        let restore = note.is_some_and(|n| n.unknown > 0);
        let geometry = layout.tree(text.as_deref(), empty, restore);
        let move_to = |id, r: ui_core::Rect| {
            unsafe {
                SetWindowPos(
                    child(self.hwnd, id),
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            }
            .map_err(error)
        };
        if let Some(message) = &text {
            unsafe { SetWindowTextW(child(self.hwnd, NOTICE), &HSTRING::from(message.as_str())) }
                .map_err(error)?;
            move_to(NOTICE, geometry.notice)?;
            move_to(RESTORE, geometry.restore)?;
        }
        if !empty {
            send(
                child(self.hwnd, TREE),
                TVM_SETITEMHEIGHT,
                geometry.row_height as usize,
                0,
            );
            move_to(TREE, geometry.tree)?;
        }
        for (id, show) in [(TREE, !empty), (NOTICE, text.is_some()), (RESTORE, restore)] {
            unsafe {
                let _ = ShowWindow(child(self.hwnd, id), if show { SW_SHOWNA } else { SW_HIDE });
            }
        }
        Ok(())
    }

    fn insert(tree: HWND, rows: &[Row]) -> AppResult<Vec<isize>> {
        let mut handles = vec![0; rows.len()];
        for (i, row) in rows.iter().enumerate() {
            if !row.displayed {
                continue;
            }
            let mut text = row_text(row);
            let item = TVINSERTSTRUCTW {
                hParent: row.parent.map_or(TVI_ROOT, |p| HTREEITEM(handles[p])),
                hInsertAfter: TVI_LAST,
                Anonymous: TVINSERTSTRUCTW_0 {
                    itemex: TVITEMEXW {
                        mask: TVIF_TEXT | TVIF_PARAM | TVIF_STATE | TVIF_STATEEX,
                        state: (if row.checked() { VISIBLE } else { HIDDEN })
                            | if row.kind == Kind::Folder {
                                TVIS_BOLD.0
                            } else {
                                0
                            },
                        stateMask: TVIS_STATEIMAGEMASK.0 | TVIS_BOLD.0,
                        uStateEx: if row.masked { TVIS_EX_DISABLED.0 } else { 0 },
                        pszText: PWSTR(text.as_mut_ptr()),
                        lParam: LPARAM(i as isize),
                        ..Default::default()
                    },
                },
            };
            let handle = send(tree, TVM_INSERTITEMW, 0, (&raw const item) as isize);
            if handle == 0 {
                return Err("无法载入菜单项".into());
            }
            handles[i] = handle;
        }
        for (row, &handle) in rows.iter().zip(&handles) {
            if handle != 0 && row.expanded {
                send(tree, TVM_EXPAND, TVE_EXPAND.0 as usize, handle);
            }
        }
        Ok(handles)
    }
}
