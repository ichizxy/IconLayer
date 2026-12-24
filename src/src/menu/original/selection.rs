//! The provider assigns commands; a skin owns only their presentation.
//! Bind before tracking, witness a live choice, then reconcile the one
//! TrackPopupMenuEx result. No second QueryContextMenu or invocation.
use super::*;
use layout::Lineage;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

mod bin;
#[cfg(test)]
mod delayed;
use bin::Bin;

#[derive(Clone)]
enum Binding {
    Shell {
        offset: u32,
        verb: Option<String>,
        delayed_data: Option<usize>,
    },
    Empty(Bin),
    Desktop {
        choice: Choice,
        stamp: usize,
    },
}

impl Binding {
    fn shell(context: &IContextMenu, offset: u32) -> Option<Self> {
        let verb = catalog::canonical(context, offset);
        // Even when no safe presentation slot could be attached, never
        // dispatch an empty-bin offset, including a lazily populated one.
        (verb.as_deref() != Some("empty") && verb.as_deref() != Some("emptyrecyclebin")).then_some(
            Self::Shell {
                offset,
                verb,
                delayed_data: None,
            },
        )
    }

    fn verify(&self, context: &IContextMenu) -> AppResult<()> {
        let changed = match self {
            Self::Shell { offset, verb, .. } => catalog::canonical(context, *offset) != *verb,
            Self::Empty(bin) => !bin.bound(context),
            Self::Desktop { .. } => false,
        };
        if changed {
            return Err("菜单命令绑定已改变".into());
        }
        Ok(())
    }

    fn named(&self) -> bool {
        matches!(self, Self::Shell { verb: Some(_), .. })
    }
}

type Commands = HashMap<u32, Option<(Lineage, Binding)>>;
type Pending = HashMap<u32, (Lineage, usize, Binding)>;

pub(in crate::menu) struct Selection {
    root: HMENU,
    context: IContextMenu,
    count: u32,
    menus: RefCell<HashSet<usize>>,
    pages: Option<RefCell<mirror::Pages>>,
    popup_owner: Cell<HWND>,
    commands: RefCell<Commands>,
    pending: RefCell<Pending>,
    init_revision: Cell<u64>,
    highlight: RefCell<Option<AppResult<Receipt>>>,
    checking: RefCell<Vec<Participants>>,
    retired: RefCell<HashSet<usize>>,
    revision: Cell<u64>,
    finished: Cell<bool>,
    trace: bool,
}

impl Selection {
    pub(in crate::menu) fn new(
        native: &Native,
        submenu: Option<desktop_submenu::Submenu>,
    ) -> AppResult<Self> {
        let root = native.popup.0;
        let snapshot = Lineage::snapshot(root)?;
        let mut commands = HashMap::new();
        let mut pending = HashMap::new();
        for (id, (path, data)) in snapshot.disabled {
            if let Ok(offset) = native.offset(id)
                && let Some(binding) =
                    Binding::shell(&native.context, offset).filter(Binding::named)
            {
                pending.insert(id, (path, data, binding));
            }
        }
        for (id, path) in snapshot.paths {
            let command = path.and_then(|path| {
                let binding = if id == catalog::EMPTY_BIN {
                    catalog::EmptyBin::verify(native).ok()?;
                    let bin = native.empty.as_ref()?;
                    Binding::Empty(Bin::new(bin))
                } else if let Ok(offset) = native.offset(id) {
                    Binding::shell(&native.context, offset)?
                } else {
                    Binding::Desktop {
                        choice: desktop_submenu::resolve(submenu, root, id).ok()??,
                        stamp: *snapshot
                            .enabled_data
                            .get(&id)
                            .filter(|&&stamp| stamp != 0)?,
                    }
                };
                Some((path, binding))
            });
            commands.insert(id, command);
        }
        if let Some(bin) = &native.empty {
            commands.insert(bin.source, None);
            pending.remove(&bin.source);
        }
        Ok(Self {
            root,
            context: native.context.clone(),
            count: native.count,
            menus: RefCell::new(snapshot.menus),
            pages: submenu.map(|_| RefCell::default()),
            popup_owner: Cell::default(),
            commands: RefCell::new(commands),
            pending: RefCell::new(pending),
            init_revision: Cell::default(),
            highlight: RefCell::default(),
            checking: RefCell::default(),
            retired: RefCell::default(),
            revision: Cell::default(),
            finished: Cell::default(),
            trace: std::env::var_os("ICON_LAYER_MENU_TRACE").as_deref() == Some("1".as_ref()),
        })
    }

    pub(super) fn popup_owner(&self, owner: HWND) {
        self.popup_owner.set(owner);
    }

    // Opt-in diagnostics: no captions, verbs, handles, paths or clipboard data.
    fn trace(&self, event: &str, menu: HMENU, id: u32) {
        if self.trace {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "native-menu {event} root={} live={} id={id}",
                menu == self.root,
                unsafe { IsMenu(menu) }.as_bool()
            );
        }
    }

    // The before-image belongs to this exact call, not to the last popup
    // seen by the window. A nested INIT can prove its own changes, but
    // makes the outer delta ambiguous, even if the inner handler fails.
    pub(in crate::menu) fn initialize(
        &self,
        menu: HMENU,
        dispatch: impl FnOnce() -> Option<LRESULT>,
    ) -> Option<LRESULT> {
        self.trace("init", menu, 0);
        if let Some(pages) = &self.pages {
            pages.borrow_mut().init(menu);
        }
        if self.retired.borrow_mut().remove(&(menu.0 as usize)) {
            // A reopened popup (or a reused handle) needs a fresh witness.
            if self
                .checking
                .borrow()
                .iter()
                .any(|p| related(menu, p.root, p.mirror, &p.original, &p.shown))
            {
                self.revision.set(self.revision.get().wrapping_add(1));
            }
            let mut highlight = self.highlight.borrow_mut();
            if let Some(Ok(receipt)) = highlight.as_ref()
                && receipt.related(menu)
            {
                *highlight = Some(Err("菜单选中项已改变".into()));
            }
        }
        let revision = self.init_revision.get().wrapping_add(1);
        self.init_revision.set(revision);
        let trusted = self.menus.borrow().contains(&(menu.0 as usize))
            && (menu != self.root
                || self
                    .pending
                    .borrow()
                    .values()
                    .any(|(p, ..)| p.parent == menu));
        let before = trusted.then(|| Lineage::snapshot(self.root).ok()).flatten();
        // Reserve this page's candidates before dispatch. A failed or
        // reentrant INIT cannot retry an ambiguous transition.
        let pending = self
            .pending
            .borrow_mut()
            .extract_if(|_, (path, ..)| path.parent == menu)
            .collect();
        let result = dispatch()?;
        if let Some(before) = before
            && before.menus.contains(&(menu.0 as usize))
            && self.init_revision.get() == revision
        {
            self.initialized(menu, before, revision, pending);
        }
        Some(result)
    }

    // Only a provider-initialized branch may contribute new offsets. Never
    // promote IDs from an arbitrary mirror or overwrite a previous binding.
    fn initialized(&self, menu: HMENU, before: layout::Snapshot, revision: u64, pending: Pending) {
        let Ok(snapshot) = Lineage::snapshot(self.root) else {
            return;
        };
        if !snapshot.menus.contains(&(menu.0 as usize)) {
            return;
        }
        let mut additions = Commands::new();
        let mut still_disabled = Pending::new();
        for (id, (path, data, mut binding)) in pending {
            let Some((prior, prior_data)) = before.disabled.get(&id) else {
                continue;
            };
            if prior != &path || (menu != self.root && *prior_data != data) {
                continue;
            }
            if snapshot
                .disabled
                .get(&id)
                .is_some_and(|(p, d)| *p == path && *d == data)
            {
                if binding.verify(&self.context).is_ok() {
                    still_disabled.insert(id, (path, data, binding));
                }
                continue;
            }
            if snapshot.paths.get(&id).and_then(Option::as_ref) != Some(&path) {
                continue;
            }
            if menu != self.root {
                if snapshot.enabled_data.get(&id) != Some(&data) {
                    continue;
                }
                if let Binding::Shell { delayed_data, .. } = &mut binding {
                    *delayed_data = Some(data);
                }
            }
            if binding.verify(&self.context).is_ok() {
                additions.insert(id, Some((path, binding)));
            }
        }
        // Root INIT can enable paste, but cannot introduce new offsets.
        for (id, path) in snapshot.paths {
            if menu == self.root
                || !(FIRST..FIRST + self.count).contains(&id)
                || before.paths.contains_key(&id)
                || self.commands.borrow().contains_key(&id)
            {
                continue;
            }
            let binding = path
                .filter(|p| p.under(menu))
                .and_then(|p| Some((p, Binding::shell(&self.context, id - FIRST)?)));
            additions.insert(id, binding);
        }
        // GetCommandString can also cause a nested INIT. Commit only the
        // uncontested branch's new handles and offsets.
        if self.init_revision.get() == revision {
            // GetCommandString may have removed or replaced a grey row.
            if !still_disabled.is_empty()
                && let Ok(current) = Lineage::snapshot(self.root)
            {
                still_disabled.retain(|id, (path, data, _)| {
                    current
                        .disabled
                        .get(id)
                        .is_some_and(|(p, d)| p == path && d == data)
                });
                self.pending.borrow_mut().extend(still_disabled);
            }
            additions.retain(|_, command| match command {
                Some((
                    path,
                    Binding::Shell {
                        delayed_data: Some(data),
                        ..
                    },
                )) => path.verify_enabled_slot(self.root, *data).is_ok(),
                _ => true,
            });
            if menu != self.root
                && let Ok(children) = layout::attached_menus(menu)
            {
                self.menus
                    .borrow_mut()
                    .extend(children.difference(&before.menus).copied());
            }
            self.commands.borrow_mut().extend(additions);
        }
    }

    pub(in crate::menu) fn selected(&self, w: WPARAM, l: LPARAM) {
        if l.0 == 0 {
            return; // final menu-closed notification
        }
        self.revision.set(self.revision.get().wrapping_add(1));
        let flags = (w.0 >> 16) as u32;
        let menu = HMENU(l.0 as _);
        let id = w.0 as u32 & 0xffff;
        // A popup reports a position, not a command ID.
        let command = flags & (MF_POPUP | MF_SEPARATOR).0 == 0;
        let disabled = flags & (MF_DISABLED | MF_GRAYED).0 != 0;
        if self.retired.borrow().contains(&(menu.0 as usize)) {
            // A delayed hover cannot pick a command in a closed popup or
            // overwrite a failed close. It can still invalidate a live row.
            self.trace("late-select", menu, id);
            let mut highlight = self.highlight.borrow_mut();
            if highlight.is_none() {
                *highlight = Some(Err("菜单选中项已改变".into()));
            } else if let Some(Ok(receipt)) = highlight.as_ref()
                && receipt.related(menu)
            {
                if receipt.display.parent == menu && !receipt.display.closed {
                    *highlight = Some(Err("菜单选中项已改变".into()));
                } else if command && receipt.path.id == id && disabled {
                    *highlight = Some(Err("菜单命令已禁用".into()));
                } else if let Err(e) = receipt.verify(self.root) {
                    *highlight = Some(Err(e));
                }
            }
            return;
        }
        self.trace("select", menu, id);
        let selection = if !command {
            None
        } else if disabled {
            Some(Err("菜单命令已禁用".into()))
        } else if !unsafe { IsMenu(menu) }.as_bool()
            && let Some(pages) = &self.pages
            && pages.borrow().candidate(menu, flags)
        {
            // GetMenuBarInfo can dispatch notifications, so do not hold a
            // borrow or overwrite a more recent selection after it returns.
            let revision = self.revision.get();
            let init = self.init_revision.get();
            let result = self.reopened(pages, menu, id);
            if self.revision.get() != revision
                || self.init_revision.get() != init
                || self.retired.borrow().contains(&(menu.0 as usize))
            {
                self.highlight.replace(Some(Err("菜单选中项已改变".into())));
                return;
            }
            self.trace(
                if result.is_ok() {
                    "reopened"
                } else {
                    "reject-reopened"
                },
                menu,
                id,
            );
            Some(result)
        } else {
            Some(
                self.witness(menu, id)
                    .inspect_err(|_| self.trace("reject-witness", menu, id)),
            )
        };
        self.highlight.replace(selection);
    }

    // Only the five stamped management rows can use this route. A Shell
    // offset, a label or the ID returned by TrackPopupMenuEx is not proof.
    fn reopened(&self, pages: &RefCell<mirror::Pages>, menu: HMENU, id: u32) -> AppResult<Receipt> {
        let (path, stamp) = match self.commands.borrow().get(&id).and_then(Option::as_ref) {
            Some((path, Binding::Desktop { stamp, .. })) => (path.clone(), *stamp),
            _ => return Err("菜单命令绑定已改变".into()),
        };
        let parent = mirror::visible_parent(self.popup_owner.get()).ok_or("无法核验菜单父项")?;
        let mut receipt = self.witness(path.parent, id)?;
        receipt.via = Some(pages.borrow().witness(parent, menu, &path, stamp)?);
        receipt.display.parent = menu;
        Ok(receipt)
    }

    // The presenter supplies a session token, never an offset or caption.
    // Witness the mapped provider slot while it is still live, before UNINIT.
    pub(in crate::menu) fn projected(&self, parent: HMENU, id: u32) -> AppResult<()> {
        let receipt = self.witness(parent, id)?;
        if receipt.path.parent != parent || receipt.path != receipt.display.shown {
            return Err("原始菜单分支已改变".into());
        }
        self.highlight.replace(Some(Ok(receipt)));
        Ok(())
    }

    fn witness(&self, parent: HMENU, id: u32) -> AppResult<Receipt> {
        let (path, mut binding) = self
            .commands
            .borrow()
            .get(&id)
            .cloned()
            .flatten()
            .ok_or("菜单命令已失效")?;
        let named = binding.named();
        let delayed_data = match &binding {
            Binding::Shell { delayed_data, .. } => *delayed_data,
            _ => None,
        };
        let shown = Lineage::witness(self.root, parent, id, named)?;
        if let Some(data) = delayed_data {
            path.verify_enabled_slot(self.root, data)?;
        }
        // A desktop command must stay on its original branch. A detached
        // display also has to carry that exact row's stamp (check_slot).
        if let Binding::Empty(bin) = &mut binding {
            bin.witness(self.root, shown.parent, parent, &self.commands.borrow())?;
        } else if shown != path && !named {
            return Err("菜单命令绑定已改变".into());
        }
        let checked_radio = view::checked_radio(shown.parent, id);
        let withdrawable = path == shown && binding.named() && shown.parent != self.root;
        let receipt = Receipt {
            via: None,
            path,
            binding,
            display: Display {
                named,
                delayed_data,
                root: self.root,
                shown,
                parent,
                closed: false,
                withdrawable,
            },
            checked_radio,
        };
        receipt.check_slot(self.root)?;
        Ok(receipt)
    }

    pub(in crate::menu) fn closing(&self, menu: HMENU) {
        self.trace("closing", menu, 0);
        self.check_close(menu, true);
        if let Some(pages) = &self.pages {
            let commands = self.commands.borrow();
            pages
                .borrow_mut()
                .close(self.root, menu, |id| match commands.get(&id)?.as_ref()? {
                    (_, Binding::Desktop { stamp, .. }) => Some(*stamp),
                    _ => None,
                });
        }
    }

    // Re-check revocation after the callback but before a skin can destroy
    // its popup on return from WM_UNINITMENUPOPUP.
    pub(in crate::menu) fn closed(&self, menu: HMENU) {
        self.trace("closed", menu, 0);
        self.retired.borrow_mut().insert(menu.0 as usize);
        self.check_close(menu, false);
    }

    fn check_close(&self, menu: HMENU, before: bool) {
        // GetCommandString may pump messages. Hold no TLS or RefCell borrow
        // during the COM call, and never restore a superseded selection.
        let revision = self.revision.get();
        let mut highlight = self.highlight.take();
        if let Some(Ok(receipt)) = highlight.as_mut()
            && receipt.related(menu)
        {
            let verify = || {
                let bin = matches!(receipt.binding, Binding::Empty(_));
                if before || bin {
                    receipt.binding.verify(&self.context)?;
                }
                if bin {
                    Bin::check_aliases(&self.context, self.count, &receipt.display)?;
                }
                if let Some(edge) = receipt.via
                    && !receipt.display.closed
                {
                    let Binding::Desktop { stamp, .. } = receipt.binding else {
                        return Err("菜单命令绑定已改变".into());
                    };
                    if !before || menu != receipt.display.parent {
                        return Err("菜单选中项已改变".into());
                    }
                    receipt.path.verify_enabled_slot(self.root, stamp)?;
                    return self
                        .pages
                        .as_ref()
                        .ok_or("菜单会话已失效")?
                        .borrow()
                        .verify_close(edge, &receipt.path, stamp);
                }
                receipt.verify(self.root)
            };
            self.checking.borrow_mut().push(receipt.participants());
            let result = verify();
            self.checking.borrow_mut().pop();
            if let Err(e) = result {
                self.trace(
                    if before {
                        "reject-closing"
                    } else {
                        "reject-closed"
                    },
                    menu,
                    receipt.path.id,
                );
                highlight = Some(Err(e));
            } else if self.revision.get() != revision {
                highlight = Some(Err("菜单选中项已改变".into()));
            } else if before && receipt.display.parent == menu {
                receipt.display.closed = true;
            }
        }
        self.highlight.replace(highlight);
    }

    pub(in crate::menu) fn local_bound(&self, parent: HMENU, id: u32) -> bool {
        let command = self.commands.borrow().get(&id).cloned().flatten();
        let Some((path, binding @ Binding::Shell { verb: Some(_), .. })) = command else {
            return false;
        };
        path.parent == parent
            && binding.verify(&self.context).is_ok()
            && self
                .witness(parent, id)
                .is_ok_and(|r| r.display.shown == path)
    }

    // A local popup cannot substitute a detached mirror or a root accelerator.
    pub(in crate::menu) fn local_closed(&self, parent: HMENU, id: u32) -> bool {
        self.retired.borrow().contains(&(parent.0 as usize))
            && matches!(self.highlight.borrow().as_ref(), Some(Ok(r))
                if r.path.id == id && r.path.parent == parent && r.display.parent == parent
                    && r.display.closed && r.display.shown == r.path
                    && matches!(r.binding, Binding::Shell { .. }))
    }

    pub(in crate::menu) fn resolve(&self, native: &Native, id: u32) -> AppResult<Pick> {
        self.trace("return", self.root, id);
        if self.finished.replace(true)
            || native.popup.0 != self.root
            || native.context != self.context
        {
            return Err("菜单会话已失效".into());
        }
        let receipt = match self.highlight.take().transpose()? {
            Some(receipt) => receipt,
            None => {
                // A keyboard accelerator need not send WM_MENUSELECT.
                let receipt = self.witness(self.root, id)?;
                if receipt.path.parent != self.root {
                    return Err("无法核验选中的子菜单".into());
                }
                receipt
            }
        };
        if receipt.path.id != id {
            return Err("菜单命令绑定已改变".into());
        }
        receipt
            .verify(self.root)
            .inspect_err(|_| self.trace("reject-return", receipt.display.parent, id))?;
        match receipt.binding {
            Binding::Shell { offset, verb, .. } => {
                let selected = Selected {
                    offset,
                    verb,
                    path: receipt.path,
                    checked_radio: receipt.checked_radio,
                    context: self.context.clone(),
                    display: receipt.display,
                };
                selected.verify(native)?;
                Ok(Pick::Shell(selected))
            }
            Binding::Empty(ref bin) => {
                let revision = self.revision.get();
                bin.resolve(native, &receipt.display)?;
                // Provider lookups may have changed either live menu.
                receipt.verify(self.root)?;
                if self.revision.get() != revision {
                    return Err("菜单选中项已改变".into());
                }
                Ok(Pick::Host(Choice::EmptyBin))
            }
            Binding::Desktop { choice, .. } => Ok(Pick::Host(choice)),
        }
    }
}

struct Receipt {
    via: Option<mirror::Edge>,
    path: Lineage,
    binding: Binding,
    display: Display,
    checked_radio: bool,
}

// A skin may reparent a row, then present it in a detached mirror.
// Keep both routes available even while COM has reentered the session.
struct Participants {
    root: HMENU,
    mirror: HMENU,
    original: Lineage,
    shown: Lineage,
}

fn related(menu: HMENU, root: HMENU, mirror: HMENU, original: &Lineage, shown: &Lineage) -> bool {
    menu == root
        || menu == mirror
        || [original, shown]
            .iter()
            .any(|path| path.parent == menu || path.under(menu))
}

impl Receipt {
    fn related(&self, menu: HMENU) -> bool {
        related(
            menu,
            self.display.root,
            self.display.parent,
            &self.path,
            &self.display.shown,
        )
    }

    fn participants(&self) -> Participants {
        Participants {
            root: self.display.root,
            mirror: self.display.parent,
            original: self.path.clone(),
            shown: self.display.shown.clone(),
        }
    }

    fn check_slot(&self, root: HMENU) -> AppResult<()> {
        match &self.binding {
            Binding::Empty(bin) => bin.check(root, &self.display)?,
            Binding::Desktop { stamp, .. } => {
                if unsafe { IsMenu(root) }.as_bool() {
                    desktop_submenu::verify_stamp(self.path.parent, self.path.id, *stamp)?;
                }
                let display = self.display.parent;
                if display != self.path.parent && unsafe { IsMenu(display) }.as_bool() {
                    desktop_submenu::verify_stamp(display, self.path.id, *stamp)?;
                }
            }
            Binding::Shell { .. } => {}
        }
        Ok(())
    }

    fn verify(&self, root: HMENU) -> AppResult<()> {
        if self.via.is_some() {
            if !self.display.closed || unsafe { IsMenu(self.display.parent) }.as_bool() {
                return Err("菜单选中项已改变".into());
            }
            let Binding::Desktop { stamp, .. } = self.binding else {
                return Err("菜单命令绑定已改变".into());
            };
            return self.path.verify_enabled_slot(root, stamp);
        }
        self.display.verify()?;
        self.check_slot(root)
    }
}

struct Display {
    named: bool,
    delayed_data: Option<usize>,
    root: HMENU,
    shown: Lineage,
    parent: HMENU,
    closed: bool,
    withdrawable: bool,
}

impl Display {
    fn verify(&self) -> AppResult<()> {
        if let Some(data) = self.delayed_data {
            self.shown.verify_enabled_slot(self.root, data)?;
        }
        if !self.closed {
            if Lineage::witness(self.root, self.parent, self.shown.id, self.named)? != self.shown {
                return Err("菜单命令绑定已改变".into());
            }
        } else {
            if unsafe { IsMenu(self.root) }.as_bool() {
                self.shown.verify(self.root, self.withdrawable)?;
            }
            if self.parent != self.shown.parent
                && unsafe { IsMenu(self.parent) }.as_bool()
                && !layout::display_leaf(self.parent, self.shown.id, self.named)?
            {
                return Err("菜单显示项已改变".into());
            }
        }
        // Only a witnessed close can outlive a destroyed popup. Never
        // treat a live menu with an invalid command as a destroyed one.
        Ok(())
    }
}

pub(in crate::menu) struct Selected {
    pub(super) path: Lineage,
    pub(super) checked_radio: bool,
    pub(in crate::menu) offset: u32,
    pub(in crate::menu) verb: Option<String>,
    context: IContextMenu,
    display: Display,
}

impl Selected {
    #[cfg(test)]
    pub(in crate::menu) fn is_root(&self, native: &Native) -> bool {
        self.path.parent == native.popup.0
    }

    pub(in crate::menu) fn verify(&self, native: &Native) -> AppResult<()> {
        if native.popup.0 != self.display.root
            || native.context != self.context
            || native.offset(self.path.id)? != self.offset
            || catalog::canonical(&native.context, self.offset) != self.verb
        {
            return Err("系统命令已改变".into());
        }
        self.display.verify()
    }
}
