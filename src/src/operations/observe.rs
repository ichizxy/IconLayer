//! Passive receipts for one file-command scenario on the owning STA.
//! Recording a dispatch does not authorize it or control the popup.
use super::Command;
use std::cell::RefCell;

#[derive(Clone, Copy)]
pub(crate) struct Menu {
    pub paste: Option<bool>,
    pub link: Option<bool>,
    pub undo: bool,
}

#[derive(Default)]
pub(crate) struct Observed {
    pub calls: Vec<Command>,
    pub menu: Option<Menu>,
}

thread_local! {
    static CURRENT: RefCell<Option<Observed>> = const { RefCell::new(None) };
}

pub(crate) fn capture<T>(run: impl FnOnce() -> T) -> (T, Observed) {
    struct Restore(Option<Observed>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0.take());
        }
    }

    assert!(crate::session::isolated());
    let _restore = Restore(CURRENT.replace(Some(Observed::default())));
    let result = run();
    (result, CURRENT.take().unwrap())
}

pub(crate) fn dispatched(cmd: Command) {
    CURRENT.with_borrow_mut(|t| {
        if let Some(t) = t {
            t.calls.push(cmd);
        }
    });
}

pub(crate) fn menu_state(paste: Option<bool>, link: Option<bool>, undo: bool) {
    CURRENT.with_borrow_mut(|t| {
        if let Some(t) = t {
            t.menu = Some(Menu { paste, link, undo });
        }
    });
}

pub(crate) fn menu() -> Option<Menu> {
    CURRENT.with_borrow(|t| t.as_ref()?.menu)
}

pub(crate) fn clear_menu() {
    CURRENT.with_borrow_mut(|t| t.as_mut().unwrap().menu = None);
}
