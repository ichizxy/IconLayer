//! UI Automation providers use process-local snapshot IDs, never HWND-backed
//! references to Surface, shell objects or the STA's mutable desktop model.
mod events;
#[cfg(test)]
mod panel_tests;
mod panels;
mod provider;

pub(crate) use crate::model::semantics::{PanelAction, View};
pub(crate) use panels::PanelRequest;

use crate::{
    model::{
        Rect,
        semantics::{Direction, Id, Ids, Key, ROOT, Role, Tree},
    },
    window::Surface,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicI32, AtomicUsize, Ordering::Relaxed},
    },
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ClientToScreen,
        UI::{Accessibility::*, Input::KeyboardAndMouse::GetFocus, WindowsAndMessaging::*},
    },
    core::{HRESULT, Result},
};

pub(crate) const ACTION: u32 = WM_APP + 0x5a2;

#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Focus,
    Select,
    Add,
    Remove,
    Invoke,
}

pub(crate) struct Request {
    pub action: Action,
    pub index: Option<usize>,
    pub generation: u64,
    pub revision: u64,
}

const STALE: HRESULT = HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32);
const DISABLED: HRESULT = HRESULT(UIA_E_ELEMENTNOTENABLED as i32);
const REFUSED: HRESULT = HRESULT(UIA_E_INVALIDOPERATION as i32);
static NEXT_ID: AtomicI32 = AtomicI32::new(1);
static NEXT_REQUEST: AtomicUsize = AtomicUsize::new(1);

enum Ticket {
    Desktop(Request),
    Panel(PanelRequest),
}

#[derive(Default)]
struct State {
    tree: Option<Arc<Tree>>,
    generation: Option<u64>,
    requests: HashMap<usize, (Id, Ticket)>,
}

struct Shared {
    hwnd: isize,
    state: Mutex<State>,
}

impl Shared {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as _)
    }
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn tree(&self, id: Id) -> Result<Arc<Tree>> {
        let state = self.lock();
        let tree = state.tree.as_ref().ok_or(STALE)?;
        if state.generation != Some(tree.view().generation) || !tree.contains(id) {
            return Err(STALE.into());
        }
        Ok(Arc::clone(tree))
    }
    fn request(&self, id: Id, action: Action) -> Result<()> {
        let tree = self.tree(id)?;
        if !tree.enabled(id) {
            return Err(DISABLED.into());
        }
        if tree.controls().get(id).is_some() {
            return Err(REFUSED.into());
        }
        let index = if id == ROOT {
            None
        } else {
            let item = tree.item(id).ok_or(STALE)?;
            if action == Action::Invoke && !item.invokable {
                return Err(REFUSED.into());
            }
            Some(item.index)
        };
        let req = Request {
            action,
            index,
            generation: tree.view().generation,
            revision: tree.view().revision,
        };
        self.send(id, tree.view().generation, Ticket::Desktop(req))
    }

    fn send(&self, id: Id, generation: u64, req: Ticket) -> Result<()> {
        let ticket = NEXT_REQUEST.fetch_add(1, Relaxed);
        let menu = matches!(&req, Ticket::Panel(r) if matches!(r.action, PanelAction::More(_)));
        {
            let mut state = self.lock();
            if state.generation != Some(generation) {
                return Err(STALE.into());
            }
            state.requests.insert(ticket, (id, req));
        }
        // Never marshal Rust pointers or trust message arguments as commands.
        // Reuse of this HWND cannot redeem a ticket from another Surface.
        if menu {
            // A modal menu must not keep Invoke or the caller's COM
            // apartment waiting. Dispatch revalidates even a delayed ticket.
            if unsafe { PostMessageW(Some(self.hwnd()), ACTION, WPARAM(ticket), LPARAM(0)) }
                .is_err()
            {
                self.lock().requests.remove(&ticket);
                return Err(REFUSED.into());
            }
            return Ok(());
        }
        let mut reply = 0;
        let sent = unsafe {
            SendMessageTimeoutW(
                self.hwnd(),
                ACTION,
                WPARAM(ticket),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                2000,
                Some(&mut reply),
            )
        };
        self.lock().requests.remove(&ticket);
        if sent.0 == 0 || reply != 1 {
            return Err(REFUSED.into());
        }
        Ok(())
    }
}

pub(crate) struct Bridge {
    shared: Arc<Shared>,
    ids: RefCell<Ids>,
    attached: Cell<bool>,
    closed: Cell<bool>,
}

impl Bridge {
    pub(crate) fn new(hwnd: HWND) -> Self {
        Self {
            shared: Arc::new(Shared {
                hwnd: hwnd.0 as isize,
                state: Mutex::default(),
            }),
            ids: RefCell::default(),
            attached: Cell::new(false),
            closed: Cell::new(false),
        }
    }
    pub(crate) fn object(&self, app: &Surface, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if self.closed.get() {
            return None;
        }
        self.attached.set(true);
        app.sync_access();
        self.shared.tree(ROOT).ok()?;
        let root = provider::root(&self.shared);
        Some(unsafe { UiaReturnRawElementProvider(app.hwnd, w, l, &root) })
    }
    pub(crate) fn dispatch(&self, app: &Surface, w: WPARAM) -> LRESULT {
        let req = self.shared.lock().requests.remove(&w.0);
        let ok = !self.closed.get()
            && req.is_some_and(|(id, r)| {
                self.shared.tree(id).is_ok_and(|tree| {
                    tree.enabled(id)
                        && match r {
                            Ticket::Desktop(req) => {
                                tree.item(id).map(|i| i.index) == req.index
                                    && app.access_action(req)
                            }
                            Ticket::Panel(req) => {
                                tree.controls().id(req.action.key()) == Some(id)
                                    && app.access_panel(req)
                            }
                        }
                })
            });
        LRESULT(ok as isize)
    }
    pub(crate) fn close(&self) {
        if self.closed.replace(true) || !self.attached.get() {
            return;
        }
        *self.shared.lock() = State::default();
        unsafe {
            UiaReturnRawElementProvider(self.shared.hwnd(), WPARAM(0), LPARAM(0), None);
        }
    }
    /// The same identity mapping as selection, including ambiguous hard links.
    /// No UIA calls here: rescan still holds the model borrow.
    pub(crate) fn remap(&self, generation: u64, mapping: &[Option<usize>]) {
        if !self.attached.get() || self.closed.get() {
            return;
        }
        self.shared.lock().generation = Some(generation);
        self.ids.borrow_mut().remap(mapping);
    }
}

impl Surface {
    /// Retain the same provider tree used by clients through a fatal shutdown.
    pub(crate) fn check_access_lifetime(&self) -> impl Fn() -> Option<usize> + use<> {
        self.access.attached.set(true);
        self.sync_access();
        let shared = self.access.shared.clone();
        move || shared.tree(ROOT).ok().map(|tree| tree.view().icons.len())
    }

    pub(crate) fn sync_access(&self) {
        let bridge = &self.access;
        if !bridge.attached.get() || bridge.closed.get() {
            return;
        }
        let mut client = RECT::default();
        let mut origin = POINT::default();
        let focused = unsafe {
            if GetClientRect(self.hwnd, &mut client).is_err()
                || !ClientToScreen(self.hwnd, &mut origin).as_bool()
            {
                return;
            }
            GetFocus() == self.hwnd
        };
        let previous = bridge.shared.lock().tree.clone();
        let bounds = Rect {
            left: origin.x,
            top: origin.y,
            right: origin.x + client.right,
            bottom: origin.y + client.bottom,
        };
        let Some(view) = self.access_snapshot(previous.as_deref().map(Tree::view), Some(bounds))
        else {
            return;
        };
        if previous
            .as_ref()
            .is_some_and(|tree| tree.unchanged(&view, focused))
        {
            return;
        }
        let tree = Arc::new(Tree::project(
            view,
            focused,
            &mut bridge.ids.borrow_mut(),
            previous.as_deref(),
            || NEXT_ID.fetch_add(1, Relaxed),
        ));
        {
            let mut state = bridge.shared.lock();
            state.generation = Some(tree.view().generation);
            state.tree = Some(tree.clone());
        }
        if let Some(old) = previous {
            events::changed(&bridge.shared, &old, &tree);
        }
    }
}
