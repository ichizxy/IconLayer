//! A skin may dispose of its own popup at UNINIT. Reconcile its stamped
//! leaf with the live projection before allowing that display to disappear.
use super::*;
use crate::menu::layout::Lineage;

const INVALID: &str = "菜单选择无法复核";

pub(super) struct Receipt {
    pub path: Lineage,
    pub menu: HMENU,
    pub closed: bool,
    via: Option<Edge>,
}

fn slot(menu: HMENU, position: u32) -> AppResult<MENUITEMINFOW> {
    let mut item = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_DATA | MIIM_FTYPE | MIIM_ID | MIIM_STATE,
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, position, true, &mut item) }.map_err(error)?;
    Ok(item)
}

// WM_MENUSELECT names a specific popup. Never search recursively by ID:
// a previously visited sibling may carry a matching ID in its own subtree.
fn displayed_slot(menu: HMENU, id: u32) -> AppResult<MENUITEMINFOW> {
    for pos in 0..unsafe { GetMenuItemCount(Some(menu)) } {
        let item = slot(menu, pos as u32)?;
        if item.wID == id && !item.fType.contains(MFT_SEPARATOR) {
            return Ok(item);
        }
    }
    Err(INVALID.into())
}

// A detached skin can leave dead sibling handles in the display. Only
// the owner-drawn display tolerates these; the projection stays strict.
fn displayed(root: HMENU, menu: HMENU, id: u32, item: &MENUITEMINFOW) -> AppResult<Lineage> {
    if item.fType.contains(MFT_OWNERDRAW) {
        Lineage::witness(root, menu, id, true)
    } else {
        Lineage::displayed(root, menu, id)
    }
}

// A reopened skin page can be invalid as an HMENU while USER32 still
// holds its contents via the visible parent. Query outside all tree borrows:
// GetMenuBarInfo can dispatch messages back into the owner.
pub(in crate::menu) fn visible_parent(owner: HWND) -> Option<HMENU> {
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as _,
        ..Default::default()
    };
    let thread = unsafe { GetCurrentThreadId() };
    let windows = crate::menu::probe::windows();
    if windows.len() != 2 {
        return None;
    }
    let mut parent = None;
    for hwnd in windows {
        let mut bar = MENUBARINFO {
            cbSize: size_of::<MENUBARINFO>() as _,
            ..Default::default()
        };
        if unsafe { GetMenuBarInfo(hwnd, OBJID_CLIENT, 0, &mut bar) }.is_ok()
            && (bar.hMenu.is_invalid() || parent.replace(bar.hMenu).is_some())
        {
            return None;
        }
    }
    unsafe { GetGUIThreadInfo(thread, &mut gui) }.ok()?;
    (gui.hwndMenuOwner == owner && unsafe { GetWindowThreadProcessId(owner, None) } == thread)
        .then_some(parent)
        .flatten()
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::menu) struct Edge(pub HMENU, pub i32, pub HMENU);

pub(super) struct Visit {
    pub edge: Edge,
    // None reserves every command: an unreadable sibling cannot rule
    // out a recursive hit, even when it had no direct executable leaf.
    ids: Option<Vec<u32>>,
    leaves: Vec<(Lineage, usize)>,
}

// Both the organized menu and the original desktop provider can be
// displayed through detached, owner-drawn pages. Track visits separately
// from command authority: the caller supplies only its own bound stamps.
#[derive(Default)]
pub(in crate::menu) struct Pages {
    pub(super) active: Vec<HMENU>,
    pub(super) trace: bool,
    visits: Vec<Visit>,
    reopened: Option<Edge>,
}

impl Pages {
    pub(in crate::menu) fn init(&mut self, menu: HMENU) {
        // WM_MENUSELECT is a transient hover, not the lifetime of a page.
        // A separator, a disabled row or a different submenu can interrupt
        // that stream. Bind INIT to the previously witnessed parent edge;
        // witness() checks the actual visible highlight before accepting it.
        if self.active.contains(&menu) {
            return;
        }
        self.reopened = self.active.last().and_then(|&parent| {
            if unsafe { IsMenu(menu) }.as_bool() {
                return None;
            }
            self.visits.iter().map(|v| v.edge).find(|e| {
                e.0 == parent
                    && e.2 == menu
                    && e.1 >= 0
                    && unsafe { GetSubMenu(parent, e.1) } == menu
            })
        });
        self.active.push(menu);
    }

    pub(in crate::menu) fn candidate(&self, menu: HMENU, flags: u32) -> bool {
        self.reopened.is_some_and(|edge| edge.2 == menu)
            && flags & (MF_OWNERDRAW | MF_HILITE).0 == (MF_OWNERDRAW | MF_HILITE).0
    }

    pub(in crate::menu) fn close(
        &mut self,
        root: HMENU,
        menu: HMENU,
        stamp: impl Fn(u32) -> Option<usize>,
    ) {
        // Fold descendants into their parent's reservation before retiring
        // their records. UNINIT arrives from the inside out.
        self.remember(root, menu, stamp);
        self.visits.retain(|v| v.edge.0 != menu);
        if self
            .reopened
            .is_some_and(|edge| edge.0 == menu || edge.2 == menu)
        {
            self.reopened = None;
        }
        self.active.retain(|&h| h != menu);
    }

    // Capture membership, not selection. Never learn a binding from a
    // dead handle, nor from a command returned by TrackPopupMenuEx.
    fn remember(&mut self, root: HMENU, menu: HMENU, stamp: impl Fn(u32) -> Option<usize>) {
        let [.., parent, child] = self.active.as_slice() else {
            return;
        };
        if *child != menu || *parent == root {
            return;
        }
        let pos = (0..unsafe { GetMenuItemCount(Some(*parent)) })
            .find(|&p| unsafe { GetSubMenu(*parent, p) } == menu);
        let edge = Edge(*parent, pos.unwrap_or(-1), menu);
        if !unsafe { IsMenu(menu) }.as_bool() && self.visits.iter().any(|v| v.edge == edge) {
            return;
        }
        self.visits
            .retain(|v| v.edge.0 != *parent || v.edge.2 != menu);
        self.visits.push(Visit {
            edge,
            ids: None,
            leaves: Vec::new(),
        });
        if pos.is_none() {
            return;
        }
        let Ok(page) = Lineage::display_paths(menu, |parent, pos, child| {
            let edge = Edge(parent, pos as i32, child);
            self.visits.iter().find(|v| v.edge == edge)?.ids.as_deref()
        }) else {
            return;
        };
        let Ok(source) = Lineage::snapshot(root) else {
            return;
        };
        let mut leaves = Vec::new();
        for p in 0..unsafe { GetMenuItemCount(Some(menu)) } {
            let Ok(item) = slot(menu, p as u32) else {
                return;
            };
            if item.fType.contains(MFT_OWNERDRAW)
                && stamp(item.wID) == Some(item.dwItemData)
                && matches!(page.get(&item.wID),Some(Some(p)) if p.parent==menu)
                && let Some(Some(path)) = source.paths.get(&item.wID)
            {
                leaves.push((path.clone(), item.dwItemData));
            }
        }
        let visit = self.visits.last_mut().unwrap();
        visit.ids = Some(page.into_keys().collect());
        visit.leaves = leaves;
    }

    pub(in crate::menu) fn witness(
        &self,
        parent: HMENU,
        menu: HMENU,
        path: &Lineage,
        stamp: usize,
    ) -> AppResult<Edge> {
        if unsafe { IsMenu(menu) }.as_bool() || !self.active.ends_with(&[parent, menu]) {
            return Err(INVALID.into());
        }
        let pos = crate::menu::layout::mirror_parent(parent, menu, path.id)?;
        let edge = Edge(parent, pos as i32, menu);
        if self.reopened != Some(edge) {
            return Err(INVALID.into());
        }
        self.check_edge(edge, path, stamp, true)?;
        Ok(edge)
    }

    pub(in crate::menu) fn verify_close(
        &self,
        edge: Edge,
        path: &Lineage,
        stamp: usize,
    ) -> AppResult<()> {
        let Edge(parent, pos, menu) = edge;
        if unsafe { IsMenu(menu) }.as_bool()
            || !self.active.contains(&parent)
            || crate::menu::layout::mirror_parent(parent, menu, path.id)? != pos as u32
        {
            return Err(INVALID.into());
        }
        self.check_edge(edge, path, stamp, false)
    }

    fn unique_visit(&self, edge: Edge, path: &Lineage, stamp: usize) -> bool {
        let mut matches = self.visits.iter().filter(|v| {
            v.edge.0 == edge.0 && v.ids.as_ref().is_none_or(|ids| ids.contains(&path.id))
        });
        matches.next().is_some_and(|v| {
            v.edge == edge && v.leaves.iter().any(|(p, s)| p == path && *s == stamp)
        }) && matches.next().is_none()
    }

    fn check_edge(
        &self,
        edge: Edge,
        path: &Lineage,
        stamp: usize,
        highlight: bool,
    ) -> AppResult<()> {
        let Edge(parent, pos, _) = edge;
        let id = path.id;
        let branch = slot(parent, pos as u32)?;
        if !self.unique_visit(edge, path, stamp)
            || (highlight && !branch.fState.contains(MFS_HILITE))
            || !branch.fType.contains(MFT_OWNERDRAW)
        {
            if self.trace {
                log("edge", id, false);
            }
            return Err(INVALID.into());
        }
        let result = Self::recursive_leaf(parent, id, stamp, highlight);
        if self.trace {
            log(
                if highlight {
                    "recursive"
                } else {
                    "recursive-close"
                },
                id,
                result.is_ok(),
            );
        }
        result
    }

    fn recursive_leaf(parent: HMENU, id: u32, stamp: usize, highlight: bool) -> AppResult<()> {
        let mut item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as _,
            fMask: MIIM_DATA | MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_SUBMENU,
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(parent, id, false, &mut item) }.map_err(error)?;

        Self::confirm_leaf(item, id, stamp, highlight)
    }

    pub(super) fn confirm_leaf(
        item: MENUITEMINFOW,
        id: u32,
        stamp: usize,
        highlight: bool,
    ) -> AppResult<()> {
        if item.wID != id
            || item.dwItemData != stamp
            || !item.hSubMenu.is_invalid()
            || !item.fType.contains(MFT_OWNERDRAW)
            || item.fType.contains(MFT_SEPARATOR)
            || (highlight && !item.fState.contains(MFS_HILITE))
            || item.fState.0 & MFS_DISABLED.0 != 0
        {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

fn log(event: &str, id: u32, ok: bool) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "mirror-menu {event} id={id} ok={ok}");
}

impl Tree {
    pub(super) fn remember(&mut self, menu: HMENU) {
        self.pages.close(self.root, menu, |id| {
            self.commands
                .get(id.wrapping_sub(1) as usize)?
                .as_ref()
                .map(|b| b.stamp)
        });
    }

    pub(super) fn reopened_leaf(&self, parent: HMENU, menu: HMENU, id: u32) -> AppResult<Receipt> {
        let key = self.binding(id)?;
        if !key.valid(id) {
            return Err(INVALID.into());
        }
        let path = Lineage::displayed(self.root, key.menu, id)?;
        let via = self.pages.witness(parent, menu, &path, key.stamp)?;
        Ok(Receipt {
            path,
            menu,
            closed: false,
            via: Some(via),
        })
    }

    pub(super) fn log(&self, event: &str, id: u32, ok: bool) {
        if self.trace {
            log(event, id, ok);
        }
    }

    pub(super) fn binding(&self, id: u32) -> AppResult<&Binding> {
        self.commands
            .get(id.wrapping_sub(1) as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| "未知的菜单命令".into())
    }

    pub(super) fn witness(&self, menu: HMENU, id: u32) -> AppResult<Receipt> {
        let key = self.binding(id);
        let item = displayed_slot(menu, id);
        let active = self.pages.active.contains(&menu);
        if self.trace {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "mirror-menu display id={id} bound={} source={} direct={} live={} active={active} found={} count={}",
                key.is_ok(),
                key.as_ref().is_ok_and(|k| k.valid(id)),
                key.as_ref().is_ok_and(|k| k.menu == menu),
                unsafe { IsMenu(menu) }.as_bool(),
                item.is_ok(),
                unsafe { GetMenuItemCount(Some(menu)) }
            );
        }
        let key = key?;
        let item = item?;
        let path = displayed(self.root, menu, id, &item);
        let stamped = item.dwItemData == key.stamp;
        let source = key.valid(id);
        if self.trace {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "mirror-menu witness id={id} direct={} unique={} source={source} stamp={stamped} drawn={} highlight={}",
                menu == key.menu,
                path.is_ok(),
                item.fType.contains(MFT_OWNERDRAW),
                item.fState.contains(MFS_HILITE)
            );
        }
        let path = path?;
        // A static page stays attached after UNINIT. Only INIT authorizes
        // a new witness; a previously issued receipt survives normal close.
        if !active || !source || !stamped || path.parent != key.menu {
            return Err(INVALID.into());
        }
        Ok(Receipt {
            path,
            menu,
            closed: false,
            via: None,
        })
    }
}

impl Binding {
    fn valid(&self, id: u32) -> bool {
        slot(self.menu, self.position)
            .is_ok_and(|item| item.wID == id && item.dwItemData == self.stamp)
    }
}

impl Receipt {
    pub(super) fn ready(&self) -> bool {
        self.via.is_none() || self.closed
    }

    pub(super) fn valid(&self, tree: &Tree) -> bool {
        let id = self.path.id;
        let Ok(key) = tree.binding(id) else {
            return false;
        };
        if !key.valid(id) {
            return false;
        }
        if let Some(edge) = self.via {
            return !unsafe { IsMenu(self.menu) }.as_bool()
                && self.path.verify(tree.root, false).is_ok()
                && (self.closed || tree.pages.verify_close(edge, &self.path, key.stamp).is_ok());
        }
        if self.closed && !unsafe { IsMenu(self.menu) }.as_bool() {
            return self.path.verify(tree.root, false).is_ok();
        }
        displayed_slot(self.menu, id).is_ok_and(|item| {
            item.dwItemData == key.stamp
                && displayed(tree.root, self.menu, id, &item).is_ok_and(|p| p == self.path)
        })
    }
}

#[cfg(test)]
#[test]
fn recursive_close_rechecks_membership_stamp_and_enabled_state() -> AppResult<()> {
    crate::check::menus::private(|| {
        let mut tree = Tree::default();
        let root = tree.build(&[super::tests::leaf(1)], true)?;
        let path = Lineage::displayed(root.0, root.0, 1)?;
        let edge = Edge(root.0, 0, HMENU::default());
        let stamp = tree.binding(1)?.stamp;
        let visit = |edge| Visit {
            edge,
            ids: Some(vec![path.id]),
            leaves: vec![(path.clone(), stamp)],
        };
        tree.pages.visits.push(visit(edge));
        assert!(tree.pages.unique_visit(edge, &path, stamp));
        tree.pages.visits.push(visit(Edge(root.0, 1, root.0)));
        assert!(!tree.pages.unique_visit(edge, &path, stamp));
        tree.remember(root.0);
        assert!(tree.pages.visits.is_empty());

        let check = || Pages::recursive_leaf(root.0, 1, stamp, false);
        let set = |data, state| {
            let item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as _,
                fMask: MIIM_DATA | MIIM_FTYPE | MIIM_STATE,
                fType: MFT_OWNERDRAW,
                dwItemData: data,
                fState: state,
                ..Default::default()
            };
            unsafe { SetMenuItemInfoW(root.0, 0, true, &item) }.map_err(error)
        };
        set(stamp, MFS_ENABLED)?;
        check()?;
        set(stamp, MFS_GRAYED)?;
        assert!(check().is_err());
        set(stamp + 1, MFS_ENABLED)?;
        assert!(check().is_err());
        unsafe { DeleteMenu(root.0, 0, MF_BYPOSITION) }.map_err(error)?;
        assert!(check().is_err());
        Ok(())
    })
}

#[cfg(test)]
#[test]
fn nested_sibling_reserves_recursive_id_even_without_direct_leaves() -> AppResult<()> {
    crate::check::menus::private(|| {
        let mut tree = Tree::default();
        let root = tree.build(&[super::tests::leaf(1)], true)?;
        let path = Lineage::displayed(root.0, root.0, 1)?;
        let stamp = tree.binding(1)?.stamp;
        let folder = |children| Row {
            label: "group".into(),
            enabled: true,
            folder: true,
            children,
            ..Default::default()
        };
        let display = Tree::default().build(
            &[
                folder(vec![]),
                folder(vec![folder(vec![super::tests::leaf(1)])]),
            ],
            true,
        )?;
        let sibling = unsafe { GetSubMenu(display.0, 1) };
        let nested = unsafe { GetSubMenu(sibling, 0) };
        let data = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as _,
            fMask: MIIM_DATA,
            dwItemData: stamp,
            ..Default::default()
        };
        unsafe { SetMenuItemInfoW(nested, 0, true, &data) }.map_err(error)?;
        let edge = Edge(display.0, 0, unsafe { GetSubMenu(display.0, 0) });
        tree.pages.visits.push(Visit {
            edge,
            ids: Some(vec![1]),
            leaves: vec![(path.clone(), stamp)],
        });
        assert!(tree.pages.unique_visit(edge, &path, stamp));
        tree.pages.active.extend([display.0, sibling]);
        tree.remember(sibling);
        assert!(tree.pages.visits[1].leaves.is_empty());
        assert!(tree.pages.visits[1].ids.as_ref().unwrap().contains(&1));
        assert!(!tree.pages.unique_visit(edge, &path, stamp));
        tree.pages.visits[1].ids = None;
        assert!(!tree.pages.unique_visit(edge, &path, stamp));
        Ok(())
    })
}

#[cfg(test)]
#[test]
fn closing_nested_display_reserves_only_proven_descendants() -> AppResult<()> {
    crate::check::menus::private(|| {
        for (id, record, expected) in [(2, true, true), (1, true, false), (2, false, false)] {
            let mut tree = Tree::default();
            let original = tree.build(&[super::tests::leaf(1)], true)?;
            let path = Lineage::displayed(original.0, original.0, 1)?;
            let stamp = tree.binding(1)?.stamp;
            let folder = |children: Vec<Row>| Row {
                lazy: children.is_empty().then_some(0),
                label: "branch".into(),
                folder: true,
                enabled: true,
                children,
                ..Default::default()
            };
            let root =
                Tree::default().build(&[folder(vec![]), folder(vec![folder(vec![])])], true)?;
            let edge = Edge(root.0, 0, unsafe { GetSubMenu(root.0, 0) });
            let sibling = unsafe { GetSubMenu(root.0, 1) };
            let nested = unsafe { GetSubMenu(sibling, 0) };
            unsafe { AppendMenuW(nested, MF_OWNERDRAW, id, None) }.map_err(error)?;
            tree.pages.visits.push(Visit {
                edge,
                ids: Some(vec![1]),
                leaves: vec![(path.clone(), stamp)],
            });
            tree.pages.init(root.0);
            tree.pages.init(sibling);
            if record {
                tree.pages.init(nested);
                tree.remember(nested);
            }
            unsafe { DestroyMenu(nested) }.map_err(error)?;
            assert!(Lineage::snapshot(sibling).is_err());
            tree.remember(sibling);
            assert_eq!(tree.pages.unique_visit(edge, &path, stamp), expected);
            assert!(tree.pages.visits.iter().all(|v| v.edge.0 == root.0));
        }
        Ok(())
    })
}
