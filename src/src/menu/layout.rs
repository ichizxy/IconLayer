//! Shell owns the file operations; this surface owns layout. Never pass
//! a view-specific verb to the embedded view or to a covered desktop.
use super::*;
use crate::model::{Desktop, IconSize, LayoutAction as L, Sort, View};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
};
use windows::core::HSTRING;

pub(super) struct OptionRow {
    pub id: u32,
    pub title: &'static str,
    pub action: Action,
    pub split: bool,
    pub checked: bool,
    pub enabled: bool,
}

pub(super) const ARRANGE_TITLE: &str = "显示与排列(&V)";
const REFRESH: u32 = 0x8200;
type Spec = (u32, &'static str, L);
const NAME: Spec = (0x8201, "按名称(&N)", L::Sort(Sort::Name));
const KIND: Spec = (0x8202, "按类型(&T)", L::Sort(Sort::Type));
const VISIBLE: Spec = (0x8217, "显示桌面图标(&V)", L::Visible);

// The native submenu starts with these two rows even without a view.
// configure updates them in place, then appends the remaining options.
const BASE: [Spec; 2] = [NAME, KIND];
const EXTENDED: [Spec; 9] = [
    (0x8210, "按大小(&S)", L::Sort(Sort::Size)),
    (0x8211, "按修改日期(&D)", L::Sort(Sort::Modified)),
    (0x8212, "大图标(&L)", L::Size(IconSize::Large)),
    (0x8213, "中等图标(&M)", L::Size(IconSize::Medium)),
    (0x8214, "小图标(&I)", L::Size(IconSize::Small)),
    (0x8215, "自动排列图标(&A)", L::Auto),
    (0x8216, "将图标与网格对齐(&G)", L::Grid),
    VISIBLE,
    (0x8218, "恢复默认布局(&R)", L::Reset),
];

fn rows() -> impl Iterator<Item = Spec> {
    BASE.into_iter().chain(EXTENDED)
}

const fn binding((id, _, option): Spec) -> (u32, Action) {
    let action = match option {
        L::Sort(Sort::Name) => Action::ByName,
        L::Sort(Sort::Type) => Action::ByType,
        other => Action::Layout(other),
    };
    (id, action)
}

// The isolated tracker accepts a smaller, independently verified subset.
const PROBE_ACTIONS: [(u32, Action); 4] = [
    (REFRESH, Action::Refresh),
    binding(NAME),
    binding(KIND),
    binding(VISIBLE),
];

#[derive(Default)]
pub(crate) struct Arrangement {
    pub(super) current: View,
    pub(super) entries: Vec<OptionRow>,
    pub(super) undo: bool,
    pub(super) redo: bool,
}

impl Arrangement {
    pub(crate) fn read(desktop: &Desktop) -> Self {
        let current = desktop.view();
        let View {
            size,
            auto,
            grid,
            visible,
            sort,
        } = current;
        let entries = rows()
            .map(|spec @ (id, title, option)| OptionRow {
                id,
                title,
                action: binding(spec).1,
                split: matches!(option, L::Size(IconSize::Large) | L::Auto | L::Reset),
                checked: match option {
                    L::Sort(by) => sort.map(Sort::default_order) == Some(by),
                    L::Size(icon) => size == icon,
                    L::Auto => auto,
                    L::Grid => grid,
                    L::Visible => visible,
                    _ => false,
                },
                enabled: desktop.can_apply(option),
            })
            .collect();
        Self {
            current,
            entries,
            undo: desktop.can_apply(L::Undo),
            redo: desktop.can_apply(L::Redo),
        }
    }
}

impl OptionRow {
    pub(super) fn enabled_for(&self, layout: &Layout) -> bool {
        self.enabled && layout.allows(self.action)
    }
}

pub(super) fn plain_separator(menu: HMENU, index: i32) -> bool {
    if index < 0 {
        return false;
    }
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_FTYPE | MIIM_SUBMENU | MIIM_DATA,
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, index as u32, true, &mut info) }.is_ok()
        && info.fType == MFT_SEPARATOR
        && info.hSubMenu.is_invalid()
        && info.dwItemData == 0
}

fn tracing() -> bool {
    std::env::var_os("ICON_LAYER_MENU_TRACE").as_deref() == Some("1".as_ref())
}

#[track_caller]
fn require(ok: bool) -> AppResult<()> {
    if !ok && tracing() {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "native-menu reject layout:{}",
            std::panic::Location::caller().line()
        );
    }
    ok.then_some(())
        .ok_or_else(|| "系统菜单已变化，未执行操作".into())
}

// Snapshot command lineage, not display names or language-dependent
// indices. The first child handle identifies a top-level submenu branch.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Item {
    parent: HMENU,
    pos: u32,
    branch: HMENU,
    child: HMENU,
    id: u32,
    enabled: bool,
    plain: bool,
    data: usize,
}
impl Item {
    fn same_target(self, other: Self) -> bool {
        self.parent == other.parent
            && self.branch == other.branch
            && self.child == other.child
            && self.id == other.id
    }
    fn leaf(self) -> bool {
        self.child.is_invalid()
    }
}

#[derive(Default)]
struct Tree {
    items: Vec<Item>,
    seen: HashSet<usize>,
}

impl Tree {
    fn trace_slot(&self, phase: &str, root: HMENU, display: HMENU, id: u32) {
        if !tracing() {
            return;
        }
        use std::io::Write;
        let mut matches = self.items.iter().filter(|item| item.id == id);
        let _ = writeln!(
            std::io::stderr(),
            "native-menu {phase} id={id} root-display={} attached={} live={} matches={}",
            root == display,
            self.seen.contains(&(display.0 as usize)),
            unsafe { IsMenu(display) }.as_bool(),
            matches.clone().count()
        );
        for item in matches.by_ref().take(4) {
            let _ = writeln!(
                std::io::stderr(),
                "native-menu slot id={id} root={} display={} pos={} leaf={} enabled={} plain={}",
                item.parent == root,
                item.parent == display,
                item.pos,
                item.leaf(),
                item.enabled,
                item.plain
            );
        }
    }

    fn read(root: HMENU) -> AppResult<Self> {
        Self::read_display(root, false)
    }

    fn read_display(root: HMENU, skin: bool) -> AppResult<Self> {
        let mut t = Self::default();
        t.visit(root, HMENU::default(), true, 0, skin)?;
        Ok(t)
    }

    fn visit(
        &mut self,
        parent: HMENU,
        branch: HMENU,
        enabled: bool,
        depth: u32,
        skin: bool,
    ) -> AppResult<()> {
        require(depth < 16 && self.seen.insert(parent.0 as usize))?;
        let count = unsafe { GetMenuItemCount(Some(parent)) };
        // A skin may destroy a submenu on UNINIT without clearing its
        // parent's hSubMenu. Keep the popup ID reserved, but a dead handle
        // cannot supply descendants. Never skip a live but unreadable page.
        if skin && depth > 0 && count < 0 && !unsafe { IsMenu(parent) }.as_bool() {
            if tracing() {
                use std::io::Write;
                let _ = writeln!(
                    std::io::stderr(),
                    "native-menu detached dead-child depth={depth}"
                );
            }
            return Ok(());
        }
        require(count >= 0 && self.items.len() + count as usize <= 8192)?;
        for pos in 0..count as u32 {
            let mut data = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as _,
                fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_DATA,
                ..Default::default()
            };
            unsafe { GetMenuItemInfoW(parent, pos, true, &mut data) }.map_err(error)?;
            if data.fType.contains(MFT_SEPARATOR) {
                continue;
            }
            let child = data.hSubMenu;
            let item = Item {
                parent,
                pos,
                branch,
                child,
                id: data.wID,
                enabled: enabled && (data.fState.0 & (MFS_GRAYED | MFS_DISABLED).0 == 0),
                plain: !data.fType.contains(MFT_OWNERDRAW),
                data: data.dwItemData,
            };
            self.items.push(item);
            if !item.leaf() {
                self.visit(
                    child,
                    if depth == 0 { child } else { branch },
                    item.enabled,
                    depth + 1,
                    skin,
                )?;
            }
        }
        require(unsafe { GetMenuItemCount(Some(parent)) } == count)
    }

    fn unique(&self, id: u32) -> AppResult<Item> {
        let mut matches = self.items.iter().copied().filter(|i| i.id == id);
        let first = matches.next().ok_or("菜单命令已失效")?;
        require(matches.next().is_none())?;
        Ok(first)
    }

    fn available(&self, id: u32) -> AppResult<Item> {
        let i = self.unique(id)?;
        require(i.leaf() && i.enabled)?;
        Ok(i)
    }
}

// Read only existing handles. Never send initialization messages to a
// branch just to prove a command from a different branch.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Lineage {
    pub parent: HMENU,
    pub id: u32,
    ancestors: Vec<(HMENU, u32)>,
}

pub(super) struct Snapshot {
    pub menus: HashSet<usize>,
    pub paths: HashMap<u32, Option<Lineage>>,
    pub disabled: HashMap<u32, (Lineage, usize)>,
    pub enabled_data: HashMap<u32, usize>,
}

impl Lineage {
    pub fn branch(&self) -> Option<u32> {
        self.ancestors.last().map(|&(_, id)| id)
    }

    fn read(tree: &Tree, root: HMENU, parent: HMENU, id: u32) -> AppResult<Self> {
        let mut next = parent;
        let mut ancestors = Vec::new();
        while next != root {
            let item = tree
                .items
                .iter()
                .find(|i| i.child == next && i.enabled)
                .ok_or("菜单父项已失效")?;
            ancestors.push((next, item.id));
            next = item.parent;
        }
        Ok(Self {
            parent,
            id,
            ancestors,
        })
    }

    // Keep disabled, duplicate and popup IDs reserved. A later call to
    // WM_INITMENUPOPUP must not turn them into fresh provider commands.
    pub fn snapshot(root: HMENU) -> AppResult<Snapshot> {
        Self::from_tree(root, Tree::read(root)?)
    }

    // A closed display child still reserves every ID it contained. It can
    // never supply an executable path. The source tree always uses snapshot.
    pub fn display_paths<'a>(
        root: HMENU,
        closed: impl Fn(HMENU, u32, HMENU) -> Option<&'a [u32]>,
    ) -> AppResult<HashMap<u32, Option<Lineage>>> {
        let tree = Tree::read_display(root, true)?;
        let mut reserved = Vec::new();
        for item in &tree.items {
            if !item.leaf() && !unsafe { IsMenu(item.child) }.as_bool() {
                let ids =
                    closed(item.parent, item.pos, item.child).ok_or("无法复核已关闭的子菜单")?;
                require(tree.items.len() + reserved.len() + ids.len() <= 8192)?;
                reserved.extend_from_slice(ids);
            }
        }
        let mut paths = Self::from_tree(root, tree)?.paths;
        for id in reserved {
            paths.insert(id, None);
        }
        Ok(paths)
    }

    fn from_tree(root: HMENU, tree: Tree) -> AppResult<Snapshot> {
        let mut paths = HashMap::new();
        let mut disabled = HashMap::new();
        let mut enabled_data = HashMap::new();
        for item in &tree.items {
            let path = (item.enabled && item.leaf())
                .then(|| Self::read(&tree, root, item.parent, item.id))
                .transpose()?;
            if paths.insert(item.id, path).is_some() {
                paths.insert(item.id, None);
                disabled.remove(&item.id);
                enabled_data.remove(&item.id);
            } else if item.enabled && item.leaf() && item.plain && item.parent != root {
                enabled_data.insert(item.id, item.data);
            } else if item.leaf()
                && !item.enabled
                && (item.parent == root || item.plain)
                && let Ok(path) = Self::read(&tree, root, item.parent, item.id)
            {
                // A disabled ancestor is not evidence of a disabled leaf.
                disabled.insert(item.id, (path, item.data));
            }
        }
        Ok(Snapshot {
            menus: tree.seen,
            paths,
            disabled,
            enabled_data,
        })
    }

    pub fn verify_enabled_slot(&self, root: HMENU, data: usize) -> AppResult<()> {
        let tree = Tree::read(root)?;
        let item = tree.available(self.id)?;
        require(item.plain && item.data == data)?;
        require(&Self::read(&tree, root, item.parent, self.id)? == self)
    }

    pub fn under(&self, menu: HMENU) -> bool {
        self.ancestors.iter().any(|&(h, _)| h == menu)
    }

    // A detached popup must contain its own unique enabled leaf. Another
    // branch in the tracked tree cannot vouch for the selected command.
    pub fn displayed(root: HMENU, display: HMENU, id: u32) -> AppResult<Self> {
        Self::witness(root, display, id, false)
    }

    pub fn witness(root: HMENU, display: HMENU, id: u32, named: bool) -> AppResult<Self> {
        let tree = Tree::read(root)?;
        tree.trace_slot("native", root, display, id);
        let item = tree.available(id)?;
        if display != item.parent {
            require(!tree.seen.contains(&(display.0 as usize)))?;
            require(display_leaf(display, id, named)?)?;
        }
        Self::read(&tree, root, item.parent, id)
    }

    pub fn verify(&self, root: HMENU, withdrawn: bool) -> AppResult<()> {
        let tree = Tree::read(root)?;
        tree.trace_slot("verify", root, self.parent, self.id);
        if tree.items.iter().any(|i| i.id == self.id) {
            require(tree.available(self.id)?.parent == self.parent)?;
        } else {
            require(withdrawn && self.parent != root)?;
        }
        require(&Self::read(&tree, root, self.parent, self.id)? == self)
    }
}

pub(super) fn available(root: HMENU, id: u32, parent: HMENU) -> AppResult<()> {
    let row = Tree::read(root)?.available(id)?;
    require(row.parent == parent && row.plain)
}

pub(super) fn checked_branch(root: HMENU, id: u32, parent: HMENU, group: HMENU) -> AppResult<()> {
    let row = Tree::read(root)?.available(id)?;
    require(row.parent == parent && row.branch == group && row.plain)
}

pub(super) fn ids(menu: HMENU) -> AppResult<Vec<u32>> {
    Ok(Tree::read(menu)?.items.into_iter().map(|i| i.id).collect())
}

pub(super) fn validate_tree(root: HMENU) -> AppResult<()> {
    Tree::read(root).map(|_| ())
}

pub(super) fn attached_menus(root: HMENU) -> AppResult<HashSet<usize>> {
    Ok(Tree::read(root)?.seen)
}

pub(super) fn root_leaf(menu: HMENU, id: u32) -> AppResult<bool> {
    display_leaf(menu, id, false)
}

// The detached display must have no reachable competing command. The
// missing page is allowed only as an enabled, direct child of the live root.
pub(super) fn mirror_parent(root: HMENU, child: HMENU, id: u32) -> AppResult<u32> {
    let tree = Tree::read_display(root, true)?;
    require(!tree.items.iter().any(|i| i.id == id))?;
    let edge = tree
        .items
        .iter()
        .find(|i| i.child == child)
        .ok_or("菜单父项已失效")?;
    require(edge.enabled && edge.parent == root)?;
    Ok(edge.pos)
}

pub(super) fn display_leaf(menu: HMENU, id: u32, skin: bool) -> AppResult<bool> {
    let tree = Tree::read_display(menu, skin)?;
    tree.trace_slot("display", menu, menu, id);
    let item = tree.available(id)?;
    Ok(item.parent == menu && item.branch.is_invalid())
}

// Locating a presentation slot does not authorize dispatch. The source
// can be disabled, but neither command ID may be shared with another item.
pub(super) fn plain_slot(menu: HMENU, id: u32, unused: u32) -> AppResult<Option<u32>> {
    let tree = Tree::read(menu)?;
    let Ok(item) = tree.unique(id) else {
        return Ok(None);
    };
    Ok((item.parent == menu
        && item.plain
        && item.leaf()
        && !tree.items.iter().any(|i| i.id == unused)
        && unsafe { GetMenuDefaultItem(menu, 0, GMDI_USEDISABLED) } != id)
        .then_some(item.pos))
}

pub(super) struct Layout {
    root: HMENU,
    pub arrange: HMENU,
    // Attach this group to the root only for native tracking. Self-drawn
    // sessions keep the original Shell tree free of application IDs.
    pub management: RefCell<Option<Popup>>,
    pub refresh: bool,
    pub sort: bool,
    denied: HashSet<u32>,
    retained: Tree,
    root_verbs: HashMap<u32, String>,
    // RemoveMenu doesn't release the subtree. Keep it alive for the
    // lifetime of the original Shell menu, then release it exactly once.
    removed: Vec<Popup>,
    highlighted: Cell<Option<(HMENU, u32)>>,
}

#[derive(Default)]
struct Groups {
    view: Option<Item>,
    sort: Option<Item>,
    group: Option<Item>,
    refresh: Option<Item>,
    root_verbs: HashMap<u32, String>,
}
impl Groups {
    fn identify(native: &Native, tree: &Tree, view: bool, layer: bool) -> AppResult<Self> {
        let root = native.popup.0;
        let mut g = Self::default();
        for &item in &tree.items {
            require(item.id != REFRESH && !rows().any(|(id, _, _)| id == item.id))?;
            if item.parent != root {
                continue;
            }
            let Ok(offset) = native.offset(item.id) else {
                continue;
            };
            let verb = catalog::canonical(&native.context, offset);
            let (slot, leaf) = match verb.as_deref() {
                Some("view") => (&mut g.view, false),
                Some("arrange") => (&mut g.sort, false),
                Some("groupby") => (&mut g.group, false),
                Some("refresh") => (&mut g.refresh, true),
                _ => {
                    if item.leaf()
                        && let Some(verb) = verb
                    {
                        g.root_verbs.insert(item.id, verb);
                    }
                    continue;
                }
            };
            tree.unique(item.id)?;
            require(item.leaf() == leaf && item.plain && slot.replace(item).is_none())?;
        }
        if view {
            require(
                g.view.is_some()
                    && g.sort.is_some()
                    && (layer || g.group.is_some())
                    && g.refresh.is_some(),
            )?;
        }
        Ok(g)
    }
}

impl Layout {
    pub fn attach(native: &Native, view: bool, layer: bool) -> AppResult<Self> {
        let root = native.popup.0;
        let original = Tree::read(root)?;
        let groups = Groups::identify(native, &original, view, layer)?;
        // GetCommandString is external code, not an inert table lookup.
        require(Tree::read(root)?.items == original.items)?;
        let refresh = groups.refresh.is_none_or(|i| i.enabled);
        let sort = groups.sort.is_none_or(|i| i.enabled);
        let mut erase = [groups.view, groups.group, groups.sort, groups.refresh]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        erase.sort_by_key(|i| std::cmp::Reverse(i.pos));
        let mut denied = HashSet::new();
        for i in &original.items {
            if erase
                .iter()
                .any(|p| p.same_target(*i) || (!p.leaf() && p.child == i.branch))
            {
                native.offset(i.id)?;
                original.unique(i.id)?;
                denied.insert(i.id);
            }
        }
        let mut removed = Vec::new();
        for row in erase {
            require(unsafe { GetSubMenu(root, row.pos as i32) } == row.child)?;
            if row.leaf() {
                require(unsafe { GetMenuItemID(root, row.pos as i32) } == row.id)?;
            }
            unsafe { RemoveMenu(root, row.pos, MF_BYPOSITION) }.map_err(error)?;
            if !row.leaf() {
                removed.push(Popup(row.child));
            }
        }
        // A detached layout block often leaves a leading separator. Clean
        // that boundary before tracking, not after the first selection.
        while plain_separator(root, 0) {
            unsafe { RemoveMenu(root, 0, MF_BYPOSITION) }.map_err(error)?;
        }
        let retained = Tree::read(root)?;
        require(retained.items.iter().all(|i| !denied.contains(&i.id)))?;
        let popup = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
        let group = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
        let enabled = |yes| if yes { MF_ENABLED } else { MF_GRAYED };
        unsafe {
            for (id, label, _) in BASE {
                AppendMenuW(
                    popup.0,
                    MF_STRING | enabled(sort),
                    id as usize,
                    &HSTRING::from(label),
                )
                .map_err(error)?;
            }
            AppendMenuW(
                group.0,
                MF_STRING | enabled(refresh),
                REFRESH as usize,
                &HSTRING::from(shortcuts::REFRESH.title),
            )
            .map_err(error)?;
            InsertMenuW(
                group.0,
                0,
                MF_BYPOSITION | MF_POPUP,
                popup.0.0 as usize,
                &HSTRING::from(ARRANGE_TITLE),
            )
            .map_err(error)?;
        }
        let arrange = popup.0;
        std::mem::forget(popup);
        Ok(Self {
            root,
            arrange,
            management: RefCell::new(Some(group)),
            refresh,
            sort,
            denied,
            retained,
            root_verbs: groups.root_verbs,
            removed,
            highlighted: Cell::new(None),
        })
    }

    // The optional management branch must not own refresh or arrangement.
    // Move only the host-created child, never a provider-owned submenu.
    pub(super) fn expose_layout(&self, group: Popup) -> AppResult<()> {
        unsafe {
            require(GetSubMenu(group.0, 0) == self.arrange)?;
            RemoveMenu(group.0, 0, MF_BYPOSITION).map_err(error)?;
            let arrange = Popup(self.arrange);
            let n = GetMenuItemCount(Some(self.root));
            if n > 0 && !plain_separator(self.root, n - 1) {
                AppendMenuW(self.root, MF_SEPARATOR, 0, None).map_err(error)?;
            }
            AppendMenuW(
                self.root,
                MF_POPUP,
                self.arrange.0 as _,
                &HSTRING::from(ARRANGE_TITLE),
            )
            .map_err(error)?;
            std::mem::forget(arrange);
            let flags = if self.refresh {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            };
            AppendMenuW(
                self.root,
                flags,
                REFRESH as _,
                &HSTRING::from(shortcuts::REFRESH.title),
            )
            .map_err(error)?;
        }
        Ok(())
    }

    pub fn configure(&self, view: &Arrangement) -> AppResult<()> {
        // Background Shell groups were detached in attach(). Only our
        // submenu is extended here. Verified Name/Type IDs stay in place.
        unsafe {
            require(GetMenuItemCount(Some(self.arrange)) == BASE.len() as i32)?;
            for row in &view.entries {
                let flags = if row.enabled_for(self) {
                    MF_ENABLED
                } else {
                    MF_GRAYED
                } | if row.checked {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                if row.split {
                    AppendMenuW(self.arrange, MF_SEPARATOR, 0, None).map_err(error)?;
                }
                if BASE.iter().any(|&(id, _, _)| row.id == id) {
                    ModifyMenuW(
                        self.arrange,
                        row.id,
                        MF_BYCOMMAND | MF_STRING | flags,
                        row.id as usize,
                        &HSTRING::from(row.title),
                    )
                    .map_err(error)?;
                } else {
                    AppendMenuW(
                        self.arrange,
                        MF_STRING | flags,
                        row.id as usize,
                        &HSTRING::from(row.title),
                    )
                    .map_err(error)?;
                }
            }
        }
        Ok(())
    }

    pub fn actions(&self) -> &'static [(u32, Action)] {
        &PROBE_ACTIONS
    }

    fn allows(&self, action: Action) -> bool {
        self.sort
            || !matches!(
                action,
                Action::ByName | Action::ByType | Action::Layout(L::Sort(_))
            )
    }

    pub fn selected(&self, w: WPARAM, l: LPARAM) {
        if l.0 == 0 {
            return;
        }
        let flags = (w.0 >> 16) as u32;
        self.highlighted.set(
            (flags & (MF_POPUP | MF_SEPARATOR | MF_DISABLED | MF_GRAYED).0 == 0)
                .then_some((HMENU(l.0 as _), w.0 as u32 & 65535)),
        );
    }

    pub fn command(&self, id: u32, management: HMENU) -> AppResult<Option<Choice>> {
        let item = self.current(id)?;
        if id == REFRESH {
            let at_root = management == self.arrange;
            let (parent, branch) = if at_root {
                (self.root, HMENU::default())
            } else {
                (management, management)
            };
            require(self.refresh && item.parent == parent && item.branch == branch)?;
            return Ok(Some(Choice::Application(Action::Refresh)));
        }
        if let Some(spec) = rows().find(|&(v, _, _)| v == id) {
            let (_, action) = binding(spec);
            require(
                item.parent == self.arrange
                    && item.branch == management
                    && item.plain
                    && self.allows(action),
            )?;
            return Ok(Some(Choice::Application(action)));
        }
        self.shell(&item)?;
        Ok(None)
    }

    fn current(&self, id: u32) -> AppResult<Item> {
        let tree = Tree::read(self.root)?;
        // A handler may have changed the tree during menu initialization.
        // A detached view branch or one of its IDs must not re-enter under
        // a different parent, even if that branch now has a new child ID.
        require(
            tree.items.iter().all(|i| !self.denied.contains(&i.id))
                && self
                    .removed
                    .iter()
                    .all(|p| !tree.seen.contains(&(p.0.0 as usize))),
        )?;
        tree.available(id)
    }

    fn shell(&self, item: &Item) -> AppResult<()> {
        require(!self.denied.contains(&item.id))?;
        if self.retained.items.iter().any(|old| old.id == item.id) {
            let old = self.retained.available(item.id)?;
            return require(old.same_target(*item));
        }
        // A lazy verb must actually have been selected inside a retained
        // Shell branch. A new root ID or a removed/recycled target is unsafe.
        require(
            !item.branch.is_invalid()
                && self
                    .retained
                    .items
                    .iter()
                    .any(|p| p.parent == self.root && p.child == item.branch && p.enabled)
                && self.highlighted.get() == Some((item.parent, item.id)),
        )
    }

    /// The presenter does not send WM_MENUSELECT. Admit only a leaf whose
    /// exact parent chain was reconciled against its session at selection.
    pub fn projected(&self, parent: HMENU, id: u32) -> AppResult<()> {
        let item = self.current(id)?;
        require(item.parent == parent && item.plain)?;
        self.highlighted.set(Some((parent, id)));
        self.shell(&item)
    }

    pub fn verify_shell(&self, id: u32, verb: Option<&str>) -> AppResult<()> {
        let item = self.current(id)?;
        // Root background leaves need a canonical identity on the original
        // query and again after all native callbacks, even in complete mode.
        if item.parent == self.root {
            require(verb.is_some() && self.root_verbs.get(&id).map(String::as_str) == verb)?;
        }
        self.shell(&item)
    }
}

#[test]
fn detached_skin_keeps_live_conflicts_after_sibling_destruction() -> AppResult<()> {
    unsafe {
        let root = Popup(CreatePopupMenu().map_err(error)?);
        let display = Popup(CreatePopupMenu().map_err(error)?);
        let dead = CreatePopupMenu().map_err(error)?;
        let live = CreatePopupMenu().map_err(error)?;
        for menu in [root.0, display.0] {
            AppendMenuW(menu, MF_OWNERDRAW, 4, None).map_err(error)?;
        }
        for child in [dead, live] {
            AppendMenuW(
                display.0,
                MF_POPUP,
                child.0 as _,
                windows::core::w!("child"),
            )
            .map_err(error)?;
        }
        let witness = || Lineage::witness(root.0, display.0, 4, true);
        witness()?;
        DestroyMenu(dead).map_err(error)?;
        assert!(Lineage::displayed(root.0, display.0, 4).is_err());
        assert!(root_leaf(display.0, 4).is_err());
        witness()?;
        AppendMenuW(live, MF_OWNERDRAW, 4, None).map_err(error)?;
        assert!(witness().is_err());
        RemoveMenu(live, 0, MF_BYPOSITION).map_err(error)?;
        let _ = EnableMenuItem(display.0, 4, MF_BYCOMMAND | MF_GRAYED);
        assert!(witness().is_err());
        drop(display);
    }
    Ok(())
}

#[test]
fn reserved_replaced_and_lazy_commands_require_proof() {
    // Opaque identities only; no Win32 call or actual command.
    let handle = |n| HMENU(std::ptr::without_provenance_mut(n));
    let root = handle(1);
    let branch = handle(2);
    let parent = Item {
        parent: root,
        pos: 1,
        branch: HMENU::default(),
        child: branch,
        id: 11,
        enabled: true,
        plain: true,
        data: 0,
    };
    let leaf = Item {
        parent: branch,
        branch,
        child: HMENU::default(),
        id: 12,
        ..parent
    };
    let mut layout = Layout {
        root,
        arrange: handle(3),
        management: RefCell::default(),
        refresh: true,
        sort: true,
        denied: HashSet::from([13]),
        root_verbs: HashMap::new(),
        retained: Tree {
            items: vec![parent, leaf],
            ..Default::default()
        },
        removed: Vec::new(),
        highlighted: Cell::default(),
    };
    assert!(layout.shell(&leaf).is_ok());
    assert!(
        layout
            .shell(&Item {
                parent: root,
                ..leaf
            })
            .is_err()
    );
    assert!(
        layout
            .shell(&Item {
                branch: handle(4),
                ..leaf
            })
            .is_err()
    );
    let lazy = Item { id: 14, ..leaf };
    assert!(layout.shell(&lazy).is_err());
    layout.highlighted.set(Some((branch, 14)));
    assert!(layout.shell(&lazy).is_ok());
    layout.highlighted.set(Some((branch, 13)));
    assert!(layout.shell(&Item { id: 13, ..lazy }).is_err());
    layout.retained.items.push(leaf);
    assert!(layout.shell(&leaf).is_err());
}
