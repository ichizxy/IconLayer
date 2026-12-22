//! Borrow one verified callback-bitmap child from the live Shell session.
use super::*;
use std::cell::Cell;
mod input;

impl Catalog {
    // Only an already populated, flat callback-bitmap page can be borrowed.
    // Never initialize a painted page twice or bypass organizational rules.
    pub(in crate::menu) fn local(
        &mut self,
        index: usize,
        req: &Request<'_>,
        shell: &Native,
        trigger: presenter::Trigger,
        validate: &dyn Fn() -> crate::failure::HostResult<()>,
    ) -> crate::failure::HostResult<presenter::Local> {
        use presenter::Local;
        let p = &mut self.projection;
        let Some(Page::Native(branch)) = p.pages.get(index) else {
            return Ok(Local::Paint);
        };
        let [link] = branch.chain.as_slice() else {
            return Ok(Local::Paint);
        };
        let menu = link.item.child;
        if p.selection.is_none()
            || p.loaded.contains_key(&index)
            || p.stale_pages.contains(&index)
            || req.items.is_empty()
            || shell.layout.is_some()
            || unsafe { GetMenuItemCount(Some(menu)) } != 1
            || unsafe { GetFocus() } != req.owner
            || !unsafe { GetCapture() }.is_invalid()
        {
            return Ok(Local::Paint);
        }
        let leaf = Entry::read(menu, 0, shell.count)?;
        if !leaf.callback
            || !leaf.child.is_invalid()
            || !leaf.enabled
            || leaf.separator
            || leaf.offset.is_none()
            || settings::has_menu_rules(visibility::scope(req.items))
            || p.provider
                .as_ref()
                .is_none_or(|provider| provider.v2.is_none() && provider.v3.is_none())
        {
            return Ok(Local::Paint);
        }
        if !p
            .selection
            .as_ref()
            .is_some_and(|s| s.local_bound(menu, leaf.id))
        {
            return Ok(Local::Paint);
        }
        let check = || {
            validate()?;
            branch.verify(shell)?;
            if unsafe { GetMenuItemCount(Some(menu)) } != 1
                || Entry::read(menu, 0, shell.count)? != leaf
                || unsafe { GetFocus() } != req.owner
                || !unsafe { GetCapture() }.is_invalid()
            {
                return Err("原始子菜单已改变".into());
            }
            layout::validate_tree(shell.popup.0).map_err(crate::failure::HostError::from)
        };
        check()?;
        let Some(input) = input::Monitor::start(trigger) else {
            return Ok(Local::Paint);
        };
        let route = Rc::new(Routing {
            local: Some(LocalGuard {
                input,
                link: link.clone(),
                count: shell.count,
                leaf: leaf.clone(),
                phase: Cell::default(),
                busy: Cell::default(),
                failed: Cell::default(),
            }),
            owner: req.owner,
            provider: Provider::new(&shell.context),
            group: None,
            submenu: None,
            original: p.selection.take(),
            layout: None,
            filter: RefCell::default(),
            failure: RefCell::default(),
        });
        let id = route.track(
            menu,
            POINT {
                x: trigger.rect.right,
                y: trigger.rect.top,
            },
        );
        let outcome = route.local.as_ref().unwrap().input.finish(req.owner, id);
        let guarded = route.local.as_ref().is_some_and(LocalGuard::complete);
        p.selection = Rc::try_unwrap(route)
            .map_err(|_| "原始菜单仍在使用")?
            .original;
        if matches!(outcome, Some(Local::Dismiss)) {
            return Ok(Local::Dismiss);
        }
        check()?;
        if !guarded {
            return Err("局部原生菜单回调失效".into());
        }
        if id == 0 {
            return Ok(outcome.unwrap_or(Local::Cancel));
        }
        if id != leaf.id
            || !p
                .selection
                .as_ref()
                .is_some_and(|s| s.local_closed(menu, id))
        {
            return Err("无法核验原始子菜单选择".into());
        }
        // Reserve the next unused presenter token. Only finish consumes it;
        // do not synthesize a normal projected choice after UNINIT.
        let token = usize::MAX;
        p.local_pick = Some((token, id));
        Ok(Local::Selected(token))
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Phase {
    #[default]
    Waiting,
    Open,
    Closed,
}

pub(in crate::menu) struct LocalGuard {
    input: input::Monitor,
    link: Link,
    count: u32,
    leaf: Entry,
    phase: Cell<Phase>,
    busy: Cell<bool>,
    failed: Cell<bool>,
}

impl LocalGuard {
    fn complete(&self) -> bool {
        self.phase.get() == Phase::Closed && !self.failed.get() && !self.busy.get()
    }

    fn reject(&self) {
        if !self.failed.replace(true) {
            let _ = unsafe { EndMenu() };
        }
    }

    fn valid(&self, selection: &original::Selection) -> bool {
        let menu = self.link.item.child;
        // Verify the original verb first: GetCommandString can pump messages.
        selection.local_bound(menu, self.leaf.id)
            && !self.failed.get()
            && unsafe { GetSubMenu(self.link.parent, self.link.pos as _) } == menu
            && unsafe { GetMenuItemCount(Some(menu)) } == 1
            && Entry::read(menu, 0, self.count).is_ok_and(|row| row == self.leaf)
            && layout::validate_tree(self.link.parent).is_ok()
    }

    pub(in crate::menu) fn forward(
        &self,
        route: &Routing,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> Option<LRESULT> {
        if self.busy.replace(true) {
            self.reject();
            return None;
        }
        let result = self.dispatch(route, msg, w, l);
        self.busy.set(false);
        result
    }

    fn dispatch(&self, route: &Routing, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let selection = route.original.as_ref()?;
        let menu = self.link.item.child;
        if msg == WM_MENUSELECT && l.0 == 0 {
            return None;
        }
        let open = self.phase.get() == Phase::Open;
        let expected = match msg {
            WM_INITMENUPOPUP => self.phase.get() == Phase::Waiting && w.0 == menu.0 as usize,
            WM_UNINITMENUPOPUP => open && w.0 == menu.0 as usize,
            WM_MENUSELECT => {
                open && l.0 == menu.0 as isize
                    && (w.0 as u32 & 0xffff) == self.leaf.id
                    && ((w.0 >> 16) as u32 & (MF_POPUP | MF_SEPARATOR | MF_DISABLED | MF_GRAYED).0)
                        == 0
            }
            WM_MENUCHAR => open && l.0 == menu.0 as isize,
            WM_DRAWITEM | WM_MEASUREITEM => open,
            _ => false,
        };
        if !expected {
            self.reject();
            return None;
        }
        // Even a rejected page must balance a forwarded INIT, exactly once.
        if msg == WM_UNINITMENUPOPUP {
            self.phase.set(Phase::Closed);
            if !self.failed.get() && !self.valid(selection) {
                self.reject();
            }
            selection.closing(menu);
            if !self.failed.get() && !self.valid(selection) {
                self.reject();
            }
            let result = route.provider.message(msg, w, l);
            selection.closed(menu);
            if result.is_none() || (!self.failed.get() && !self.valid(selection)) {
                self.reject();
            }
            return result;
        }
        if self.failed.get() || !self.valid(selection) {
            self.reject();
            return None;
        }
        let result = match msg {
            WM_INITMENUPOPUP => {
                self.phase.set(Phase::Open);
                selection.initialize(menu, || {
                    // USER32 sees a popup root; the provider owns a child.
                    let result = route.provider.message(msg, w, LPARAM(self.link.pos as _));
                    if result.is_none() || !self.valid(selection) {
                        self.reject();
                        return None;
                    }
                    result
                })
            }
            WM_MENUSELECT => {
                selection.selected(w, l);
                None
            }
            _ => route.provider.message(msg, w, l),
        };
        if (matches!(msg, WM_DRAWITEM | WM_MEASUREITEM) && result.is_none())
            || !self.valid(selection)
        {
            self.reject();
            return None;
        }
        result
    }
}
