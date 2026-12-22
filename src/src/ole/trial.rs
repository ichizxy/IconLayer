//! Single-use, copy-only trial endpoint. An Explorer drag cannot currently
//! present an issued identity: this endpoint is deliberately available only
//! to the two windows in the non-input fixture, never to an interactive mode.
use super::{
    Host, data,
    files::{Native, Sources},
};
use crate::{
    AppResult,
    live::trial::dnd::{self, Pair, Route},
    model::Point,
    shell,
    window::{State, Window},
};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    rc::{Rc, Weak},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ScreenToClient,
        System::{Com::*, Memory::*, Ole::*, SystemServices::*},
        UI::{Shell::DROPFILES, WindowsAndMessaging::*},
    },
    core::{IUnknown, Interface, Ref, Result, implement},
};

mod checks;
pub(crate) use checks::check;

fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

// No Shell parsing, path normalization, short-name expansion, stat, or
// traversal of a caller path. Require a single, exactly spelled wide string.
fn matches_bytes(bytes: &[u8], expected: &OsStr) -> bool {
    if bytes.len() < size_of::<DROPFILES>() {
        return false;
    }
    let head = unsafe { bytes.as_ptr().cast::<DROPFILES>().read_unaligned() };
    let offset = head.pFiles as usize;
    let wide = head.fWide;
    if !wide.as_bool() || offset < size_of::<DROPFILES>() || !offset.is_multiple_of(2) {
        return false;
    }
    let Some(body) = bytes.get(offset..) else {
        return false;
    };
    let mut pairs = body.chunks_exact(2);
    expected
        .encode_wide()
        .chain([0, 0])
        .all(|u| pairs.next() == Some(u.to_le_bytes().as_slice()))
}

fn exact_offer(data: &IDataObject, expected: &OsStr) -> bool {
    unsafe {
        let Ok(mut medium) = data.GetData(&format()) else {
            return false;
        };
        let exact = if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let h = medium.u.hGlobal;
            let len = GlobalSize(h);
            if len == 0 || len > 128 * 1024 {
                false
            } else {
                let p = GlobalLock(h);
                if p.is_null() {
                    false
                } else {
                    let ok = matches_bytes(std::slice::from_raw_parts(p.cast(), len), expected);
                    let _ = GlobalUnlock(h);
                    ok
                }
            }
        } else {
            false
        };
        ReleaseStgMedium(&mut medium);
        exact
    }
}

#[derive(Clone)]
struct Endpoint {
    hwnd: HWND,
    state: Weak<RefCell<State>>,
}

impl Endpoint {
    fn new(app: &Window) -> Self {
        Self {
            hwnd: app.hwnd,
            state: Rc::downgrade(&app.state),
        }
    }
    fn hit(&self, pt: POINTL, expected: &OsStr, blank: bool) -> Option<Point> {
        let state = self.state.upgrade()?;
        if !state.can_commit() {
            return None;
        }
        let mut p = POINT { x: pt.x, y: pt.y };
        if unsafe { WindowFromPoint(p) } != self.hwnd
            || !unsafe { ScreenToClient(self.hwnd, &mut p) }.as_bool()
        {
            return None;
        }
        let s = state.try_borrow().ok()?;
        let at = Point {
            x: p.x + s.canvas.bounds.left,
            y: p.y + s.canvas.bounds.top,
        };
        if !s.desktop.in_work_area(at) {
            return None;
        }
        match s.desktop.hit(at) {
            None if blank && s.root().source == expected => {}
            Some(id) if !blank && s.items()[id].source == expected => {}
            _ => return None,
        }
        Some(Point { x: p.x, y: p.y })
    }
    fn feedback(&self, at: Option<Point>) {
        if let Some(s) = self.state.upgrade() {
            s.feedback(at, false);
        }
    }
}

struct Hover {
    // All native negotiation uses the newly bound object, never the offer.
    native: Native,
    trusted: IDataObject,
    sources: Sources,
}

struct Ticket {
    pair: Weak<Pair>,
    source: Endpoint,
    start: POINTL,
    dest: Endpoint,
    issued: IUnknown,
    layout: crate::screens::Layout,
    active: Cell<bool>,
    busy: Cell<bool>,
    hover: RefCell<Option<Hover>>,
    dispatched: Cell<bool>,
    before_revoke: Cell<Option<Binding>>,
}

impl Ticket {
    fn stop(&self) {
        self.active.set(false);
        self.clear();
    }

    fn clear(&self) {
        self.dest.feedback(None);
        drop(self.hover.take());
    }

    fn current(&self, pt: POINTL) -> Option<(Rc<Pair>, Point)> {
        if !self.active.get() || self.dispatched.get() {
            return None;
        }
        let pair = self.pair.upgrade()?;
        pair.verify().ok()?;
        if crate::screens::Layout::physical().ok()? != self.layout {
            return None;
        }
        self.source.hit(self.start, pair.source(), false)?;
        let at = self
            .dest
            .hit(pt, &pair.target().source, pair.route != Route::Folder)?;
        self.active.get().then_some((pair, at))
    }

    fn issued(&self, data: Option<&IDataObject>, pair: &Pair) -> bool {
        data.is_some_and(|d| {
            d.cast::<IUnknown>().is_ok_and(|id| id == self.issued)
                && self.active.get()
                && exact_offer(d, pair.source())
        })
    }

    fn bind(&self, pair: &Pair) -> Option<Hover> {
        let names = std::slice::from_ref(pair.source());
        let sources = Sources::capture(names).ok()?;
        let trusted = data::outbound(shell::data_object(names, self.source.hwnd).ok()?).ok()?;
        if !sources.unchanged(&trusted) || !self.active.get() {
            return None;
        }
        let native = Native::bind(self.dest.hwnd, &pair.target().source, &sources).ok()?;
        (!native.bin && native.current()).then_some(Hover {
            native,
            trusted,
            sources,
        })
    }

    fn execute(
        &self,
        event: Event<'_>,
        keys: MODIFIERKEYS_FLAGS,
        pt: POINTL,
        allowed: DROPEFFECT,
    ) -> Option<DROPEFFECT> {
        let release = matches!(event, Event::Drop(_));
        let expected = if release {
            MK_CONTROL
        } else {
            MK_CONTROL | MK_LBUTTON
        };
        if keys != expected || !allowed.contains(DROPEFFECT_COPY) {
            return None;
        }
        let (pair, at) = self.current(pt)?;
        let mut hover = match event {
            Event::Enter(data) => {
                self.clear();
                if !self.issued(data, &pair) {
                    return None;
                }
                self.current(pt)?;
                self.bind(&pair)?
            }
            Event::Over | Event::Drop(_) => self.hover.take()?,
        };
        if let Event::Drop(data) = event {
            if !self.issued(data, &pair)
                || !hover.sources.unchanged(&hover.trusted)
                || !hover.native.current()
                || self.current(pt)?.1 != at
            {
                return None;
            }
            // Authorization ends before a pumping Drop, even on error or
            // ambiguous completion. There is no fallback or second attempt.
            self.dispatched.set(true);
            self.active.set(false);
            let result = hover
                .native
                .finish(&hover.trusted, keys, pt, DROPEFFECT_COPY);
            return Some(result.unwrap_or(DROPEFFECT_NONE));
        }
        if !hover.native.current()
            || self.current(pt)?.1 != at
            || hover
                .native
                .hover(&hover.trusted, keys, pt, DROPEFFECT_COPY)
                != DROPEFFECT_COPY
            || self.current(pt)?.1 != at
        {
            return None;
        }
        self.dest.feedback(Some(at));
        self.hover.replace(Some(hover));
        Some(DROPEFFECT_COPY)
    }
}

#[derive(Clone, Copy)]
enum Event<'a> {
    Enter(Option<&'a IDataObject>),
    Over,
    Drop(Option<&'a IDataObject>),
}

#[implement(IDropTarget)]
struct TrialTarget(Rc<Ticket>);

impl TrialTarget {
    fn dispatch(
        &self,
        event: Event<'_>,
        keys: MODIFIERKEYS_FLAGS,
        pt: POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let ticket = &self.0;
        if effect.is_null() {
            ticket.stop();
            return Err(E_POINTER.into());
        }
        let allowed = unsafe { effect.replace(DROPEFFECT_NONE) };
        if ticket.busy.replace(true) {
            ticket.stop();
            return Ok(());
        }
        let sent_before = ticket.dispatched.get();
        let result = ticket
            .execute(event, keys, pt, allowed)
            .unwrap_or(DROPEFFECT_NONE);
        if result == DROPEFFECT_NONE || matches!(event, Event::Drop(_)) {
            ticket.clear();
        }
        let phase = match event {
            Event::Enter(_) => "Enter",
            Event::Over => "Over",
            Event::Drop(_) => "Drop",
        };
        println!(
            r#"{{"dnd":"{phase}","point":[{},{}],"keys":{},"allowed":{},"effect":{},"sent":{}}}"#,
            pt.x,
            pt.y,
            keys.0,
            allowed.0,
            result.0,
            !sent_before && ticket.dispatched.get()
        );
        unsafe { effect.write(result) };
        ticket.busy.set(false);
        Ok(())
    }
}

impl IDropTarget_Impl for TrialTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.dispatch(Event::Enter(data.as_ref()), keys, *pt, effect)
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.dispatch(Event::Over, keys, *pt, effect)
    }
    fn DragLeave(&self) -> Result<()> {
        if self.0.busy.replace(true) {
            self.0.stop();
        } else {
            self.0.clear();
            self.0.busy.set(false);
        }
        println!(r#"{{"dnd":"Leave"}}"#);
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.dispatch(Event::Drop(data.as_ref()), keys, *pt, effect)
    }
}

struct Registration {
    ticket: Rc<Ticket>,
    target: IDropTarget,
}

#[derive(Clone, Copy)]
struct Binding {
    hidden: bool,
    registered: bool,
}

impl Binding {
    // Private STA only. Probe the real OLE slot with an inert target.
    // An empty slot temporarily accepts the probe: undo only that probe.
    fn read(hwnd: HWND) -> AppResult<Self> {
        dnd::private()?;
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return Err("投放目标窗口已失效".into());
            }
            let probe = super::target::new(Weak::new());
            let registered = match RegisterDragDrop(hwnd, &probe) {
                Err(e) if e.code() == DRAGDROP_E_ALREADYREGISTERED => true,
                Err(e) => return Err(shell::error(e)),
                Ok(()) => {
                    RevokeDragDrop(hwnd).map_err(shell::error)?;
                    false
                }
            };
            let hidden = !IsWindowVisible(hwnd).as_bool()
                && GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 == 0;
            Ok(Self { hidden, registered })
        }
    }

    fn ready(self) -> bool {
        self.hidden && self.registered
    }
}

impl Registration {
    fn arm(
        pair: &Rc<Pair>,
        source: &Window,
        start: POINTL,
        dest: &Window,
        data: &IDataObject,
    ) -> AppResult<Self> {
        pair.verify()?;
        let ticket = Rc::new(Ticket {
            pair: Rc::downgrade(pair),
            source: Endpoint::new(source),
            start,
            dest: Endpoint::new(dest),
            issued: data.cast().map_err(shell::error)?,
            layout: crate::screens::Layout::physical()?,
            active: Cell::new(true),
            busy: Cell::new(false),
            hover: RefCell::default(),
            dispatched: Cell::new(false),
            before_revoke: Cell::new(None),
        });
        let target: IDropTarget = TrialTarget(ticket.clone()).into();
        unsafe { RegisterDragDrop(dest.hwnd, &target) }.map_err(shell::error)?;
        Ok(Self { ticket, target })
    }

    fn checked_close(self) -> AppResult<()> {
        let ticket = self.ticket.clone();
        let hwnd = ticket.dest.hwnd;
        drop(self);
        crate::window::outcome(Ok(()))?;
        let before = ticket.before_revoke.get().ok_or("未见投放目标撤销记录")?;
        let after = Binding::read(hwnd)?;
        println!(
            r#"{{"dnd":"revoke","hwnd":{},"hidden_before":{},"registered_before":{},"revoke_ok":true,"hidden_after":{},"registered_after":{}}}"#,
            hwnd.0 as usize, before.hidden, before.registered, after.hidden, after.registered
        );
        if !before.ready() || !after.hidden || after.ready() {
            return Err("投放目标未按隐藏、撤销顺序关闭".into());
        }
        Ok(())
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.ticket.stop();
        let hwnd = self.ticket.dest.hwnd;
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        let before = Binding::read(hwnd);
        let revoked = unsafe { RevokeDragDrop(hwnd) }.map_err(shell::error);
        crate::window::record_teardown(before.and_then(|observed| {
            revoked?;
            self.ticket.before_revoke.set(Some(observed));
            Ok(())
        }));
    }
}
