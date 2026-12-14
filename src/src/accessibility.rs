//! UI Automation providers use process-local snapshot IDs, never HWND-backed
//! references to Surface, shell objects or the STA's mutable desktop model.
mod events;
mod provider;

use crate::{model::Rect, window::Surface};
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

#[derive(PartialEq, Eq)]
pub(crate) struct View {
    pub generation: u64,
    pub revision: u64,
    pub enabled: bool,
    pub visible: bool,
    pub caption: Option<(usize, Rect)>,
    pub icons: Vec<Icon>,
}

#[derive(PartialEq, Eq)]
pub(crate) struct Icon {
    pub index: usize,
    pub name: String,
    pub rect: Rect,
    pub native_image: Option<Rect>,
    pub layer: crate::model::Layer,
    pub selected: bool,
    pub focused: bool,
    pub enabled: bool,
    pub invokable: bool,
}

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
type Id = i32;
const ROOT: Id = 0;
static NEXT_ID: AtomicI32 = AtomicI32::new(1);
static NEXT_REQUEST: AtomicUsize = AtomicUsize::new(1);

struct Tree {
    view: View,
    bounds: Rect,
    focus: Option<Id>,
    // Same reading order as keyboard navigation, independent of paint order.
    order: Vec<Id>,
    slots: HashMap<Id, usize>,
}

impl Tree {
    fn item(&self, id: Id) -> Result<&Icon> {
        let &index = self.slots.get(&id).ok_or(STALE)?;
        Ok(&self.view.icons[index])
    }

    fn enabled(&self, id: Id) -> bool {
        self.view.enabled && (id == ROOT || self.item(id).is_ok_and(|item| item.enabled))
    }
}

#[derive(Default)]
struct State {
    tree: Option<Arc<Tree>>,
    generation: Option<u64>,
    requests: HashMap<usize, (Id, Request)>,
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
        if state.generation != Some(tree.view.generation)
            || id != ROOT && !tree.slots.contains_key(&id)
        {
            return Err(STALE.into());
        }
        Ok(Arc::clone(tree))
    }
    fn request(&self, id: Id, action: Action) -> Result<()> {
        let tree = self.tree(id)?;
        if !tree.enabled(id) {
            return Err(DISABLED.into());
        }
        let index = if id == ROOT {
            None
        } else {
            let item = tree.item(id)?;
            if action == Action::Invoke && !item.invokable {
                return Err(REFUSED.into());
            }
            Some(item.index)
        };
        let ticket = NEXT_REQUEST.fetch_add(1, Relaxed);
        let req = Request {
            action,
            index,
            generation: tree.view.generation,
            revision: tree.view.revision,
        };
        {
            let mut state = self.lock();
            if state.generation != Some(req.generation) {
                return Err(STALE.into());
            }
            state.requests.insert(ticket, (id, req));
        }
        // Never marshal Rust pointers or trust message arguments as commands.
        // Reuse of this HWND cannot redeem a ticket from another Surface.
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
    ids: RefCell<HashMap<usize, Id>>,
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
        let root = provider::simple(&self.shared, ROOT);
        Some(unsafe { UiaReturnRawElementProvider(app.hwnd, w, l, &root) })
    }
    pub(crate) fn dispatch(&self, app: &Surface, w: WPARAM) -> LRESULT {
        let req = self.shared.lock().requests.remove(&w.0);
        let ok = !self.closed.get()
            && req.is_some_and(|(id, r)| {
                self.shared.tree(id).is_ok_and(|tree| {
                    tree.enabled(id) && tree.item(id).ok().map(|i| i.index) == r.index
                }) && app.access_action(r)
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
        let old = self.ids.take();
        self.ids.replace(
            mapping
                .iter()
                .enumerate()
                .filter_map(|(i, prev)| Some((i, *old.get(&(*prev)?)?)))
                .collect(),
        );
    }
}

impl Surface {
    /// Retain the same provider tree used by clients through a fatal shutdown.
    pub(crate) fn check_access_lifetime(&self) -> impl Fn() -> Option<usize> + use<> {
        self.access.attached.set(true);
        self.sync_access();
        let shared = self.access.shared.clone();
        move || shared.tree(ROOT).ok().map(|tree| tree.view.icons.len())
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
        let Some(mut view) = self.access_data() else {
            return;
        };
        let focused = focused && view.enabled;
        let bounds = Rect {
            left: origin.x,
            top: origin.y,
            right: origin.x + client.right,
            bottom: origin.y + client.bottom,
        };
        for rect in view
            .icons
            .iter_mut()
            .flat_map(|item| std::iter::once(&mut item.rect).chain(item.native_image.as_mut()))
            .chain(view.caption.as_mut().map(|(_, r)| r))
        {
            rect.left += origin.x;
            rect.right += origin.x;
            rect.top += origin.y;
            rect.bottom += origin.y;
        }
        let previous = bridge.shared.lock().tree.clone();
        if previous
            .as_ref()
            .is_some_and(|t| t.view == view && t.bounds == bounds && t.focus.is_some() == focused)
        {
            return;
        }
        let mut ids = bridge.ids.borrow_mut();
        let mut order = Vec::with_capacity(view.icons.len());
        let mut slots = HashMap::with_capacity(view.icons.len());
        let mut focus = focused.then_some(ROOT);
        for (i, item) in view.icons.iter().enumerate() {
            let id = *ids
                .entry(item.index)
                .or_insert_with(|| NEXT_ID.fetch_add(1, Relaxed));
            if item.focused && focused {
                focus = Some(id);
            }
            slots.insert(id, i);
            order.push(id);
        }
        if order.is_empty() {
            ids.clear();
        }
        drop(ids);
        let tree = Arc::new(Tree {
            view,
            bounds,
            focus,
            order,
            slots,
        });
        {
            let mut state = bridge.shared.lock();
            state.generation = Some(tree.view.generation);
            state.tree = Some(tree.clone());
        }
        if let Some(old) = previous {
            events::changed(&bridge.shared, &old, &tree);
        }
    }
}
