//! Event bridge for a system-rendered view. All interfaces and callbacks stay
//! on one STA; no interface is held by State, so the browser cannot form a cycle.
mod callbacks;
mod identity;
use super::super::{notification::UiNotification, ole};
use crate::{application::AppResult, domain::catalog::ItemTarget};
use identity::Identity;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Ole::IObjectWithSite},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{IUnknown, Interface, Ref, implement},
};
pub(super) const READY: u32 = WM_APP + 48;
const OPEN_LIMIT: usize = 8;
#[derive(Default)]
pub(super) struct Events {
    pub selection: Option<Vec<ItemTarget>>,
    pub opens: Vec<Vec<ItemTarget>>,
    pub focused: Option<bool>,
    pub error: Option<String>,
}
#[derive(Default)]
pub(super) struct Stats {
    pub service_queries: u32,
    pub selection_changes: u32,
    pub default_commands: u32,
    pub rejected_callbacks: u32,
}
struct State {
    parent: Identity,
    active: Option<Rc<Identity>>,
    closed: bool,
    revision: u64,
    dirty: bool,
    posted: bool,
    focused: Option<bool>,
    opens: VecDeque<(u64, IDataObject)>,
    error: Option<String>,
    stats: Stats,
    notify: Rc<dyn Fn()>,
}
#[implement(
    IServiceProvider,
    ICommDlgBrowser3,
    IExplorerBrowserEvents,
    Agile = false
)]
struct Site(Rc<RefCell<State>>);
pub(super) struct InputSite {
    state: Rc<RefCell<State>>,
    site: IUnknown,
    notification: RefCell<Option<UiNotification>>,
}
pub(super) struct Binding {
    input: InputSite,
    browser: IExplorerBrowser,
    cookie: u32,
}
impl InputSite {
    pub fn new(parent: HWND) -> AppResult<Self> {
        let identity = Identity::host(parent, 0)?;
        let notification = UiNotification::new(parent.0, READY);
        let state = Rc::new(RefCell::new(State {
            parent: identity,
            active: None,
            closed: false,
            revision: 0,
            dirty: false,
            posted: false,
            focused: None,
            opens: VecDeque::new(),
            error: None,
            stats: Stats::default(),
            notify: Rc::new(notification.notifier()),
        }));
        Ok(Self {
            site: Site(state.clone()).into(),
            state,
            notification: RefCell::new(Some(notification)),
        })
    }
    pub fn site(&self) -> &IUnknown {
        &self.site
    }
    pub fn connect(self, browser: &IExplorerBrowser) -> AppResult<Binding> {
        let events: IExplorerBrowserEvents = self.site.cast()?;
        let cookie = unsafe { browser.Advise(&events)? };
        Ok(Binding {
            input: self,
            browser: browser.clone(),
            cookie,
        })
    }
    fn retire(&self) {
        // Invalidate posting before clearing identities and before host teardown.
        self.notification.borrow_mut().take();
        let pending = {
            let mut state = self.state.borrow_mut();
            state.closed = true;
            state.parent.invalidate();
            state.active = None;
            state.dirty = false;
            state.posted = false;
            state.focused = None;
            std::mem::take(&mut state.opens)
        };
        drop(pending);
    }
}
impl Drop for InputSite {
    fn drop(&mut self) {
        self.retire();
    }
}
impl Binding {
    pub fn callback(&self) -> windows::core::Result<ICommDlgBrowser> {
        self.input.site.cast()
    }
    pub fn stats(&self) -> std::cell::Ref<'_, Stats> {
        std::cell::Ref::map(self.input.state.borrow(), |state| &state.stats)
    }
    pub fn invalidate_pending(&self) -> AppResult<()> {
        let (pending, notify) = {
            let mut state = self.input.state.borrow_mut();
            if state.closed {
                return Err("原生输入桥已关闭".into());
            }
            state.revision = state.revision.checked_add(1).ok_or("原生视图修订已耗尽")?;
            let pending = std::mem::take(&mut state.opens);
            state.dirty = true;
            (pending, state.schedule())
        };
        drop(pending);
        if let Some(notify) = notify {
            notify();
        }
        Ok(())
    }
    pub fn drain(&self, view: &IShellView) -> AppResult<Events> {
        let (active, revision) = {
            let state = self.input.state.borrow();
            (
                if state.parent.valid() {
                    state.active.clone()
                } else {
                    None
                },
                state.revision,
            )
        };
        if !active.is_some_and(|active| active.accepts(view)) {
            return Ok(Events::default());
        }
        let (dirty, opens, mut output) = {
            let mut state = self.input.state.borrow_mut();
            state.posted = false;
            (
                std::mem::take(&mut state.dirty),
                std::mem::take(&mut state.opens),
                Events {
                    focused: state.focused.take(),
                    error: state.error.take(),
                    ..Default::default()
                },
            )
        };
        if dirty {
            output.selection = Some(selection(view)?);
        }
        for (stamp, data) in opens {
            if stamp == revision {
                output.opens.push(ole::read_items(&data)?);
            }
        }
        // Any nested COM call above may dispatch a newer view or retire it.
        let current = {
            let current = self.input.state.borrow();
            if current.closed || current.revision != revision || !current.parent.valid() {
                return Ok(Events::default());
            }
            current.active.clone()
        };
        if !current.is_some_and(|identity| identity.accepts(view)) {
            return Ok(Events::default());
        }
        Ok(output)
    }
    pub fn drain_current(&self) -> AppResult<Events> {
        let unavailable = {
            let state = self.input.state.borrow();
            state.closed || !state.parent.valid()
        };
        if unavailable {
            return Ok(Events::default());
        }
        let view: IShellView = unsafe { self.browser.GetCurrentView()? };
        self.drain(&view)
    }
    pub fn retire(&self) {
        self.input.retire();
    }
}
impl Drop for Binding {
    fn drop(&mut self) {
        self.input.retire();
        unsafe {
            let _ = self.browser.Unadvise(self.cookie);
            if let Ok(site) = self.browser.cast::<IObjectWithSite>() {
                let _ = site.SetSite(None::<&IUnknown>);
            }
        }
    }
}
impl State {
    fn schedule(&mut self) -> Option<Rc<dyn Fn()>> {
        if self.closed || self.posted || !self.parent.valid() {
            return None;
        }
        self.posted = true;
        Some(self.notify.clone())
    }
}
fn selection(view: &IShellView) -> AppResult<Vec<ItemTarget>> {
    let folder: IFolderView = view.cast()?;
    if unsafe { folder.ItemCount(SVGIO_SELECTION)? } == 0 {
        return Ok(Vec::new());
    }
    let data: IDataObject = unsafe { view.GetItemObject(SVGIO_SELECTION)? };
    Ok(ole::read_items(&data)?)
}
