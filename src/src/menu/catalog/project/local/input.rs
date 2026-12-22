//! USER32 owns capture during tracking. Observe on the painted panel's
//! UI thread; never dispatch a click or borrow the live Session here.
use super::*;
use crate::model::Point;
use presenter::{Local, Trigger};

const TIMER: usize = 0x4d50;

pub(super) struct Monitor {
    trigger: Trigger,
    last: Cell<(Point, bool)>,
    result: Cell<Option<Local>>,
}

fn sample() -> Option<(Point, bool)> {
    if crate::session::isolated() {
        #[cfg(test)]
        return presenter::sample();
        #[cfg(not(test))]
        return None;
    }
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p).ok()?;
        let down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
            .iter()
            .any(|key| GetKeyState(key.0 as _) < 0);
        Some((Point { x: p.x, y: p.y }, down))
    }
}

impl Monitor {
    pub(super) fn start(trigger: Trigger) -> Option<Self> {
        let last = Cell::new(sample()?);
        (unsafe { SetTimer(Some(trigger.parent), TIMER, 15, Some(tick)) } != 0).then(|| Self {
            trigger,
            last,
            result: Cell::default(),
        })
    }

    fn observe(&self, owner: HWND, menu: HMENU) -> Option<Local> {
        if unsafe { GetFocus() } != owner {
            return Some(Local::Dismiss);
        }
        let Some((p, down)) = sample() else {
            return Some(Local::Dismiss);
        };
        let (last, held) = self.last.replace((p, down));
        let at = POINT { x: p.x, y: p.y };
        // The native popup can flip over the painted panel at a screen edge.
        if unsafe { WindowFromPoint(at) } == self.trigger.parent {
            if last != p && !self.trigger.rect.contains(p) {
                return Some(Local::Return(p));
            }
        } else if down && !held && unsafe { MenuItemFromPoint(Some(owner), menu, at) } < 0 {
            return Some(Local::Dismiss);
        }
        None
    }

    pub(super) fn finish(&self, owner: HWND, id: u32) -> Option<Local> {
        let outcome = self.result.take();
        if unsafe { GetFocus() } != owner || (id != 0 && outcome.is_some()) {
            return Some(Local::Dismiss);
        }
        // An outside press can terminate tracking before the next tick.
        if id == 0 && outcome.is_none() {
            let (p, down) = sample()?;
            if down
                && !self.last.get().1
                && unsafe { WindowFromPoint(POINT { x: p.x, y: p.y }) } != self.trigger.parent
            {
                return Some(Local::Dismiss);
            }
        }
        outcome
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = unsafe { KillTimer(Some(self.trigger.parent), TIMER) };
    }
}

unsafe extern "system" fn tick(parent: HWND, _: u32, timer: usize, _: u32) {
    let Some(route) = ROUTE.with_borrow(Clone::clone) else {
        return;
    };
    let Some(local) = &route.local else { return };
    let monitor = &local.input;
    if timer == TIMER
        && monitor.trigger.parent == parent
        && local.phase.get() == Phase::Open
        && let Some(result) = monitor.observe(route.owner, local.link.item.child)
    {
        monitor.result.set(Some(result));
        if unsafe { EndMenu() }.is_err() {
            local.reject();
        } else {
            #[cfg(test)]
            if crate::session::isolated() {
                println!("mixed: painted timer EndMenu=ok");
            }
        }
    }
}
