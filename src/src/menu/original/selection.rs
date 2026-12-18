//! The provider assigns commands; a skin owns only their presentation.
//! Bind before tracking, witness a live choice, then reconcile the one
//! TrackPopupMenuEx result. No second QueryContextMenu or invocation.
use super::*;
use layout::Lineage;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

mod bin;
use bin::Bin;

#[derive(Clone)]
enum Binding {
    Shell { offset: u32, verb: Option<String> },
    Empty(Bin),
    Desktop(Choice),
}

impl Binding {
    fn shell(context: &IContextMenu, offset: u32) -> Option<Self> {
        let verb = catalog::canonical(context, offset);
        // Even when no safe presentation slot could be attached, never
        // dispatch an empty-bin offset, including a lazily populated one.
        (verb.as_deref() != Some("empty") && verb.as_deref() != Some("emptyrecyclebin"))
            .then_some(Self::Shell { offset, verb })
    }

    fn verify(&self, context: &IContextMenu) -> AppResult<()> {
        let changed = match self {
            Self::Shell { offset, verb } => catalog::canonical(context, *offset) != *verb,
            Self::Empty(bin) => !bin.bound(context),
            Self::Desktop(_) => false,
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

pub(in crate::menu) struct Selection {
    root: HMENU,
    context: IContextMenu,
    count: u32,
    menus: RefCell<HashSet<usize>>,
    commands: RefCell<Commands>,
    pending: RefCell<HashMap<u32, Binding>>,
    init_revision: Cell<u64>,
    highlight: RefCell<Option<AppResult<Receipt>>>,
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
        for id in snapshot.disabled_root {
            if let Ok(offset) = native.offset(id)
                && let Some(binding) =
                    Binding::shell(&native.context, offset).filter(Binding::named)
            {
                pending.insert(id, binding);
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
                    Binding::Desktop(desktop_submenu::resolve(submenu, root, id).ok()??)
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
            commands: RefCell::new(commands),
            pending: RefCell::new(pending),
            init_revision: Cell::default(),
            highlight: RefCell::default(),
            retired: RefCell::default(),
            revision: Cell::default(),
            finished: Cell::default(),
            trace: std::env::var_os("ICON_LAYER_MENU_TRACE").as_deref() == Some("1".as_ref()),
        })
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
        if self.retired.borrow_mut().remove(&(menu.0 as usize)) {
            // A reopened popup (or a reused handle) needs a fresh witness.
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
            && (menu != self.root || !self.pending.borrow().is_empty());
        let before = trusted.then(|| Lineage::snapshot(self.root).ok()).flatten();
        let result = dispatch()?;
        if let Some(before) = before
            && before.menus.contains(&(menu.0 as usize))
            && self.init_revision.get() == revision
        {
            self.initialized(menu, before, revision);
        }
        Some(result)
    }

    // Only a provider-initialized branch may contribute new offsets. Never
    // promote IDs from an arbitrary mirror or overwrite a previous binding.
    fn initialized(&self, menu: HMENU, before: layout::Snapshot, revision: u64) {
        let Ok(snapshot) = Lineage::snapshot(self.root) else {
            return;
        };
        if !snapshot.menus.contains(&(menu.0 as usize)) {
            return;
        }
        if menu == self.root {
            // Root INIT may enable a previously disabled command (e.g.
            // paste), but cannot introduce new root offsets.
            let pending = self.pending.take();
            for (id, binding) in pending {
                if before.disabled_root.contains(&id)
                    && let Some(Some(path)) = snapshot.paths.get(&id)
                    && path.parent == menu
                    && binding.verify(&self.context).is_ok()
                    && self.init_revision.get() == revision
                {
                    self.commands
                        .borrow_mut()
                        .insert(id, Some((path.clone(), binding)));
                }
            }
            return;
        }
        let mut additions = Commands::new();
        for (id, path) in snapshot.paths {
            if !(FIRST..FIRST + self.count).contains(&id)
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
            if let Ok(children) = layout::attached_menus(menu) {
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
        } else {
            Some(
                self.witness(menu, id)
                    .inspect_err(|_| self.trace("reject-witness", menu, id)),
            )
        };
        self.highlight.replace(selection);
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
        let shown = Lineage::witness(self.root, parent, id, named)?;
        // Desktop commands stay on their actual management branch. The
        // confirmation slot has separate proof for a skin-owned popup.
        if let Binding::Empty(bin) = &mut binding {
            bin.witness(self.root, shown.parent, parent, &self.commands.borrow())?;
        } else if (shown != path && !binding.named())
            || (parent != path.parent && !matches!(binding, Binding::Shell { .. }))
        {
            return Err("菜单命令绑定已改变".into());
        }
        let checked_radio = view::checked_radio(shown.parent, id);
        let withdrawable = path == shown && binding.named() && shown.parent != self.root;
        let receipt = Receipt {
            path,
            binding,
            display: Display {
                named,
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
                receipt.verify(self.root)
            };
            if let Err(e) = verify() {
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
            Binding::Shell { offset, verb } => {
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
            Binding::Desktop(choice) => Ok(Pick::Host(choice)),
        }
    }
}

struct Receipt {
    path: Lineage,
    binding: Binding,
    display: Display,
    checked_radio: bool,
}

impl Receipt {
    // A skin may reparent a row, then present it in a detached mirror.
    // Each participant can revoke it; only the display can witness its close.
    fn related(&self, menu: HMENU) -> bool {
        menu == self.display.root
            || menu == self.path.parent
            || menu == self.display.shown.parent
            || menu == self.display.parent
    }

    fn check_slot(&self, root: HMENU) -> AppResult<()> {
        if let Binding::Empty(bin) = &self.binding {
            bin.check(root, &self.display)?;
        }
        Ok(())
    }

    fn verify(&self, root: HMENU) -> AppResult<()> {
        self.display.verify()?;
        self.check_slot(root)
    }
}

struct Display {
    named: bool,
    root: HMENU,
    shown: Lineage,
    parent: HMENU,
    closed: bool,
    withdrawable: bool,
}

impl Display {
    fn verify(&self) -> AppResult<()> {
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
