//! The catalog is learned across popups: siblings need not be contiguous.
//! Tree handles are transient. Hidden flags always use (scope, stable key).
use super::*;
use crate::settings::MenuOrigin;
use std::collections::BTreeMap;
use ui_core::Family;
use windows::core::PWSTR;

const VISIBLE: u32 = 2 << 12;
const HIDDEN: u32 = 1 << 12;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Folder,
    Command,
    // Provider subgroups and unidentified commands can only be hidden.
    NativeChild,
    Management,
    NativeLeaf,
    Collected,
}

impl Kind {
    pub fn native(self) -> bool {
        matches!(
            self,
            Self::NativeChild | Self::NativeLeaf | Self::Management
        )
    }

    pub fn fixed(self) -> bool {
        matches!(self, Self::NativeChild | Self::Management)
    }

    pub fn leaf(self) -> bool {
        matches!(self, Self::NativeLeaf | Self::Collected)
    }
}

pub(super) struct Row {
    pub key: String,
    pub label: String,
    pub parent: Option<usize>,
    pub kind: Kind,
    pub origin: Option<String>,
    pub handle: isize,
    show: bool,
}

impl Row {
    fn new(key: String, label: String, parent: Option<usize>, kind: Kind) -> Self {
        Self {
            key,
            label,
            parent,
            kind,
            origin: None,
            handle: 0,
            show: false,
        }
    }

    pub fn text(&self) -> Vec<u16> {
        // Reserve room for the folder glyph without adding a character to
        // the searchable name or to the inline editor.
        let pad = if self.kind == Kind::Folder {
            "      "
        } else {
            "\u{2002}"
        };
        pad.encode_utf16()
            .chain(self.label.encode_utf16())
            .chain([0])
            .collect()
    }
}

fn rows(entries: &[MenuEntry], scope: MenuScope, nodes: Vec<MenuNode>, query: &str) -> Vec<Row> {
    fn append(
        out: &mut Vec<Row>,
        parent: Option<usize>,
        nodes: Vec<MenuNode>,
        native: &BTreeMap<&str, &MenuEntry>,
        paths: &mut BTreeMap<Vec<String>, usize>,
    ) {
        for node in nodes {
            let i = out.len();
            match node {
                MenuNode::Folder {
                    key,
                    name,
                    children,
                } => {
                    out.push(Row::new(key, name, parent, Kind::Folder));
                    append(out, Some(i), children, native, paths);
                }
                MenuNode::Item(key) => {
                    if let Some(e) = native.get(key.as_str()).filter(|e| e.trail.is_empty()) {
                        paths.insert(vec![e.label.clone()], i);
                        out.push(Row::new(key, e.label.clone(), parent, Kind::Command));
                    }
                }
                MenuNode::Child { key, parents } => {
                    if let Some(e) = native.get(key.as_str())
                        && matches!(&e.origin, MenuOrigin::Leaf(path) if *path == parents)
                    {
                        let mut row = Row::new(key, e.label.clone(), parent, Kind::Collected);
                        row.origin = parents.last().cloned();
                        out.push(row);
                    }
                }
            }
        }
    }
    // Graft the original dynamic submenus back onto their root. Folder
    // names are never part of the provider's path or command identity.
    let current = entries.iter().filter(|e| e.scope == scope);
    let native = current.clone().map(|e| (e.key.as_str(), e)).collect();
    let mut paths = BTreeMap::new();
    let mut out = Vec::new();
    append(&mut out, None, nodes, &native, &mut paths);
    let collected: std::collections::BTreeSet<_> = out
        .iter()
        .filter(|r| r.kind == Kind::Collected)
        .map(|r| r.key.clone())
        .collect();
    for e in current.filter(|e| !e.trail.is_empty()) {
        if collected.contains(&e.key) {
            continue;
        }
        if e.origin == MenuOrigin::Management {
            out.push(Row::new(
                e.key.clone(),
                format!("{}  ›  {}", e.trail.join("  ›  "), e.label),
                None,
                Kind::Management,
            ));
            continue;
        }
        let (parent, kind) = if let MenuOrigin::Leaf(keys) = &e.origin {
            let parent = keys
                .last()
                .and_then(|k| out.iter().position(|r| r.key == *k));
            (parent, Kind::NativeLeaf)
        } else {
            (paths.get(&e.trail).copied(), Kind::NativeChild)
        };
        let mut path = e.trail.clone();
        path.push(e.label.clone());
        let label = if parent.is_none() {
            path.join("  ›  ")
        } else {
            e.label.clone()
        };
        paths.insert(path, out.len());
        out.push(Row::new(e.key.clone(), label, parent, kind));
    }
    let query = query.trim().to_lowercase();
    for i in 0..out.len() {
        out[i].show = query.is_empty()
            || out[i].parent.is_some_and(|p| out[p].show)
            || out[i].label.to_lowercase().contains(&query);
    }
    // Keep the entire route to a match. A parent match includes its submenu.
    for i in (0..out.len()).rev() {
        if out[i].show
            && let Some(p) = out[i].parent
        {
            out[p].show = true;
        }
    }
    out
}

#[derive(Clone, Copy)]
pub(super) struct Notice {
    pub scope: MenuScope,
    unknown: usize,
    empty: bool,
}

impl Notice {
    fn text(self) -> String {
        let object = match self.scope {
            MenuScope::Multiple => "多选的项目",
            MenuScope::Other => "对应图标",
            scope => scope.label(),
        };
        if self.unknown != 0 {
            format!(
                "有 {} 个隐藏项待识别，请右键单击{object}并展开子菜单。",
                self.unknown
            )
        } else if self.empty {
            format!("未找到匹配项，可右键单击{object}并展开子菜单后再搜索。")
        } else {
            format!("右键单击{object}并展开子菜单，再打开设置可看到更多项。")
        }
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
                        .is_some_and(|i| self.rows.borrow()[i].kind == Kind::Folder);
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
        let folder = self
            .rows
            .borrow()
            .get(item.lItemlParam.0 as usize)
            .is_some_and(|r| r.kind == Kind::Folder);
        let h = item.dwItemSpec as isize;
        let masked = self.masked.borrow().contains(&h);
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

    pub(super) fn blocked(&self, change: &NMTVITEMCHANGE) -> bool {
        if self.rebuilding.get() || !toggled(change) {
            return false;
        }
        self.masked.borrow().contains(&change.hItem.0)
    }

    pub(super) fn tree_changed(&self, change: &NMTVITEMCHANGE) -> AppResult<()> {
        if self.rebuilding.get() || !toggled(change) {
            return Ok(());
        }
        // Programmatic state changes need not respect TVIS_EX_DISABLED.
        // Reapply the inherited mask without changing a child's preference.
        if self.masked.borrow().contains(&change.hItem.0) {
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
        let key = {
            let rows = self.rows.borrow();
            let Some(row) = rows.get(change.lParam.0 as usize) else {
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
        self.rebuilding.set(true);
        self.descendants(change.hdr.hwndFrom, change.hItem, shown)?;
        self.rebuilding.set(false);
        self.reset_enabled();
        Ok(())
    }

    // A hidden parent masks the display, never the saved child preference.
    // Update the existing nodes in place to retain keyboard focus and scroll.
    fn descendants(&self, tree: HWND, parent: HTREEITEM, enabled: bool) -> AppResult<()> {
        let mut h = send(tree, TVM_GETNEXTITEM, TVGN_CHILD as usize, parent.0);
        while h != 0 {
            let mut item = TVITEMEXW {
                mask: TVIF_PARAM,
                hItem: HTREEITEM(h),
                ..Default::default()
            };
            if send(tree, TVM_GETITEMW, 0, (&raw mut item) as isize) == 0 {
                return Err("无法读取子菜单项".into());
            }
            let scope = self.scope();
            let shown = enabled && {
                let rows = self.rows.borrow();
                let row = rows.get(item.lParam.0 as usize).ok_or("菜单项失效")?;
                !self
                    .draft
                    .borrow()
                    .hidden
                    .contains(&(scope, row.key.clone()))
            };
            item.mask = TVIF_STATE | TVIF_STATEEX;
            item.stateMask = TVIS_STATEIMAGEMASK.0;
            item.state = if shown { VISIBLE } else { HIDDEN };
            item.uStateEx = if enabled { 0 } else { TVIS_EX_DISABLED.0 };
            if enabled {
                self.masked.borrow_mut().remove(&h);
            } else {
                self.masked.borrow_mut().insert(h);
            }
            if send(tree, TVM_SETITEMW, 0, (&raw const item) as isize) == 0 {
                return Err("无法显示子菜单状态".into());
            }
            self.descendants(tree, item.hItem, shown)?;
            h = send(tree, TVM_GETNEXTITEM, TVGN_NEXT as usize, h);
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
            for row in self.rows.borrow().iter().filter(|r| r.handle != 0) {
                let bits = send(
                    tree,
                    TVM_GETITEMSTATE,
                    row.handle as usize,
                    TVIS_EXPANDED.0 as isize,
                );
                // A previously empty folder has no disclosure state yet.
                if send(tree, TVM_GETNEXTITEM, TVGN_CHILD as usize, row.handle) != 0 {
                    expanded.insert(row.key.clone(), (bits as u32 & TVIS_EXPANDED.0) != 0);
                }
            }
            unsafe { SetWindowTextW(child(self.hwnd, SEARCH), w!("")) }.map_err(error)?;
        }
        let mut value = [0u16; 257];
        let n = unsafe { GetWindowTextW(child(self.hwnd, SEARCH), &mut value) };
        let query = String::from_utf16_lossy(&value[..n as usize]);
        let nodes = self
            .draft
            .borrow()
            .tree(scope, &self.directory.roots(scope));
        let mut rows = rows(&self.directory.entries, scope, nodes, &query);
        send(tree, WM_SETREDRAW, 0, 0);
        send(tree, TVM_DELETEITEM, 0, TVI_ROOT.0);
        self.masked.borrow_mut().clear();
        self.insert(tree, &mut rows, scope, !query.trim().is_empty(), &expanded)?;
        let selected = rows
            .iter()
            .find(|r| focus == Some(&r.key))
            .map(|r| r.handle);
        let empty = !rows.iter().any(|r| r.show);
        self.rows.replace(rows);
        send(tree, WM_SETREDRAW, 1, 0);
        let unknown = self
            .draft
            .borrow()
            .hidden
            .intersection(&self.directory.unknown)
            .filter(|(s, _)| *s == scope)
            .count();
        self.notice.set(
            (empty || unknown > 0 || !self.directory.observed.contains(&scope)).then_some(Notice {
                scope,
                unknown,
                empty,
            }),
        );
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
        let mut tree = layout.at(TREE);
        let note = self.notice.get();
        let move_to = |id, r| {
            let r = layout.scale(r);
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
        let feedback = self.feedback.borrow().clone();
        if note.is_some() || feedback.is_some() {
            let mut area = layout.at(NOTICE);
            let mut button = layout.at(RESTORE);
            if note.is_some_and(|n| n.unknown > 0) {
                area.right = button.left - 12;
            }
            let text = feedback
                .clone()
                .or_else(|| note.map(Notice::text))
                .unwrap_or_default();
            let lines = if text.chars().count() as i32 * 14 > area.right - area.left {
                2
            } else {
                1
            };
            let center = if note.is_some_and(|n| n.empty) {
                (tree.top + tree.bottom) / 2
            } else {
                tree.top + 8 + lines * 10
            };
            area.top = center - lines * 10;
            area.bottom = center + lines * 10 + 3;
            button.top = center - 17;
            button.bottom = center + 17;
            tree.top = area.bottom.max(button.bottom) + 4;
            unsafe { SetWindowTextW(child(self.hwnd, NOTICE), &HSTRING::from(text)) }
                .map_err(error)?;
            move_to(NOTICE, area)?;
            move_to(RESTORE, button)?;
        }
        let show_rows = note.is_none_or(|n| !n.empty);
        if show_rows {
            // Keep the last visible checkbox and label whole when a notice
            // or a smaller work area leaves room for a fractional row.
            let rect = layout.scale(tree);
            let available = rect.bottom - rect.top;
            let target = match layout.design.family() {
                Family::Island => 34,
                Family::Deck => 36,
                Family::Index => 28,
            };
            let ideal = layout.px(target).max(1);
            let rows = ((available + ideal - 1) / ideal).max(1);
            let height = (available / rows).max(layout.px(25));
            send(
                child(self.hwnd, TREE),
                TVM_SETITEMHEIGHT,
                height as usize,
                0,
            );
            move_to(TREE, tree)?;
        }
        for (id, show) in [
            (TREE, show_rows),
            (NOTICE, note.is_some() || feedback.is_some()),
            (RESTORE, note.is_some_and(|n| n.unknown > 0)),
        ] {
            unsafe {
                let _ = ShowWindow(child(self.hwnd, id), if show { SW_SHOWNA } else { SW_HIDE });
            }
        }
        Ok(())
    }

    fn insert(
        &self,
        tree: HWND,
        rows: &mut [Row],
        scope: MenuScope,
        searching: bool,
        expanded: &BTreeMap<String, bool>,
    ) -> AppResult<()> {
        let mut visible = vec![false; rows.len()];
        for i in 0..rows.len() {
            let row = &rows[i];
            if !row.show {
                continue;
            }
            let mut text = row.text();
            let hidden = self
                .draft
                .borrow()
                .hidden
                .contains(&(scope, row.key.clone()));
            let enabled = row.parent.is_none_or(|p| visible[p]);
            visible[i] = enabled && !hidden;
            let item = TVINSERTSTRUCTW {
                hParent: row.parent.map_or(TVI_ROOT, |p| HTREEITEM(rows[p].handle)),
                hInsertAfter: TVI_LAST,
                Anonymous: TVINSERTSTRUCTW_0 {
                    itemex: TVITEMEXW {
                        mask: TVIF_TEXT | TVIF_PARAM | TVIF_STATE | TVIF_STATEEX,
                        state: (if visible[i] { VISIBLE } else { HIDDEN })
                            | if row.kind == Kind::Folder {
                                TVIS_BOLD.0
                            } else {
                                0
                            },
                        stateMask: TVIS_STATEIMAGEMASK.0 | TVIS_BOLD.0,
                        uStateEx: if enabled { 0 } else { TVIS_EX_DISABLED.0 },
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
            if !enabled {
                self.masked.borrow_mut().insert(handle);
            }
            rows[i].handle = handle;
        }
        for row in rows.iter().filter(|r| r.handle != 0) {
            if searching
                || expanded
                    .get(&row.key)
                    .copied()
                    .unwrap_or(row.kind == Kind::Folder)
            {
                send(tree, TVM_EXPAND, TVE_EXPAND.0 as usize, row.handle);
            }
        }
        Ok(())
    }
}
