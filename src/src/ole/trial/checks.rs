use super::*;
use crate::{model::Rect, screens::Layout, window};
use windows::{
    Win32::{
        Graphics::Gdi::{ClientToScreen, MONITOR_DEFAULTTONULL, MonitorFromPoint},
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{GetCapture, VK_ESCAPE},
            Shell::SHCreateDataObject,
        },
    },
    core::{BOOL, HRESULT},
};

macro_rules! require {
    ($expr:expr) => {
        if !$expr {
            return Err(format!("D9 {}: {}", line!(), stringify!($expr)));
        }
    };
}

fn center(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn icon(app: &Window, name: &OsStr) -> AppResult<POINTL> {
    let mut p = {
        let s = app.state.borrow();
        let index = s
            .items()
            .iter()
            .position(|item| item.source == name)
            .ok_or("未显示指定试验项")?;
        let at = center(s.desktop.icon_frame(index).icon);
        require!(s.desktop.hit(at) == Some(index));
        POINT {
            x: at.x - s.canvas.bounds.left,
            y: at.y - s.canvas.bounds.top,
        }
    };
    unsafe { ClientToScreen(app.hwnd, &mut p) }
        .ok()
        .map_err(shell::error)?;
    Ok(POINTL { x: p.x, y: p.y })
}

fn monitor(layout: &Layout, pt: POINTL) -> AppResult<usize> {
    let p = POINT { x: pt.x, y: pt.y };
    require!(!unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONULL) }.is_invalid());
    layout
        .monitors
        .iter()
        .position(|m| m.work.contains(Point { x: p.x, y: p.y }))
        .ok_or("点不在工作区".into())
}

fn show(app: &Window, peer: &Window, area: Rect) -> AppResult<()> {
    unsafe {
        let _ = ShowWindow(app.hwnd, SW_SHOWNOACTIVATE);
        let w = (area.right - area.left) / 2;
        let h = (area.bottom - area.top) / 2;
        SetWindowPos(
            peer.hwnd,
            Some(HWND_TOP),
            area.right - w,
            area.top,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .map_err(shell::error)?;
    }
    app.check_error()?;
    peer.check_error()
}

fn blank(app: &Window, area: Rect, peer: bool) -> AppResult<POINTL> {
    let mut p = if peer {
        let mut r = RECT::default();
        unsafe { GetClientRect(app.hwnd, &mut r) }.map_err(shell::error)?;
        POINT {
            x: r.right - 40,
            y: r.bottom - 40,
        }
    } else {
        POINT {
            x: area.left + (area.right - area.left) / 3,
            y: area.bottom - 60,
        }
    };
    if peer {
        unsafe { ClientToScreen(app.hwnd, &mut p) }
            .ok()
            .map_err(shell::error)?;
    }
    Ok(POINTL { x: p.x, y: p.y })
}

const PRESS: MODIFIERKEYS_FLAGS = MODIFIERKEYS_FLAGS(MK_CONTROL.0 | MK_LBUTTON.0);

fn invoke(
    target: &IDropTarget,
    event: Event<'_>,
    keys: MODIFIERKEYS_FLAGS,
    pt: POINTL,
    mut effect: DROPEFFECT,
) -> AppResult<DROPEFFECT> {
    unsafe {
        match event {
            Event::Enter(data) => target.DragEnter(data, keys, pt, &mut effect),
            Event::Over => target.DragOver(keys, pt, &mut effect),
            Event::Drop(data) => target.Drop(data, keys, pt, &mut effect),
        }
    }
    .map_err(shell::error)?;
    Ok(effect)
}

// DoDragDrop has no destination restriction mechanism. The system-loop
// check always cancels, irrespective of Escape. The explicit IDropTarget
// callbacks below are not OS pointer travel or Explorer drops.
#[implement(IDropSource)]
struct CancelOnly {
    saw_escape: Rc<Cell<Option<bool>>>,
}
impl IDropSource_Impl for CancelOnly_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, _: MODIFIERKEYS_FLAGS) -> HRESULT {
        self.saw_escape.set(Some(esc.as_bool()));
        DRAGDROP_S_CANCEL
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

fn cancel(data: &IDataObject) -> AppResult<()> {
    dnd::private()?;
    let observed = Rc::new(Cell::new(None));
    let source: IDropSource = CancelOnly {
        saw_escape: observed.clone(),
    }
    .into();
    let mut effect = DROPEFFECT_NONE;
    let hr = unsafe {
        PostThreadMessageW(
            GetCurrentThreadId(),
            WM_KEYDOWN,
            WPARAM(VK_ESCAPE.0 as usize),
            LPARAM(0),
        )
        .map_err(shell::error)?;
        DoDragDrop(data, &source, DROPEFFECT_COPY, &mut effect)
    };
    let escape = observed.get().ok_or("OLE 未调用源端")?;
    let released = unsafe { GetCapture() }.is_invalid();
    println!(
        r#"{{"dnd":"DoDragDrop","policy":"cancel_only","wake":"own_queue_escape","escape_received":{escape},"hr":{},"effect":{},"capture_released":{released}}}"#,
        hr.0, effect.0
    );
    require!(escape && hr == DRAGDROP_S_CANCEL && effect == DROPEFFECT_NONE && released);
    Ok(())
}

fn negatives(reg: &Registration, pair: &Pair, data: &IDataObject, pt: POINTL) -> AppResult<()> {
    let t = &reg.target;
    let enter = Event::Enter(Some(data));
    let finish = Event::Drop(Some(data));
    let source = reg.ticket.source.hwnd;
    let other = shell::data_object(std::slice::from_ref(pair.source()), source)?;
    let unmodified = || -> AppResult<()> {
        require!(!reg.ticket.dispatched.get() && reg.ticket.hover.borrow().is_none());
        pair.verify()
    };
    for (case, keys, allowed) in [
        ("move", MK_LBUTTON, DROPEFFECT_MOVE),
        ("link", PRESS | MK_SHIFT, DROPEFFECT_LINK),
        ("no_ctrl", MK_LBUTTON, DROPEFFECT_COPY),
        ("shift", PRESS | MK_SHIFT, DROPEFFECT_COPY),
        ("alt", MODIFIERKEYS_FLAGS(PRESS.0 | MK_ALT), DROPEFFECT_COPY),
        ("right", MK_CONTROL | MK_RBUTTON, DROPEFFECT_COPY),
        ("no_copy", PRESS, DROPEFFECT_MOVE),
    ] {
        require!(invoke(t, enter, keys, pt, allowed)? == DROPEFFECT_NONE);
        require!(invoke(t, finish, MK_CONTROL, pt, DROPEFFECT_COPY)? == DROPEFFECT_NONE);
        unmodified()?;
        println!(r#"{{"dnd":"reject","case":"{case}","unchanged":true}}"#);
    }
    require!(invoke(t, Event::Enter(Some(&other)), PRESS, pt, DROPEFFECT_COPY)? == DROPEFFECT_NONE);
    println!(r#"{{"dnd":"reject","case":"unissued_object","effect":0}}"#);
    require!(invoke(t, enter, PRESS, reg.ticket.start, DROPEFFECT_COPY)? == DROPEFFECT_NONE);
    unmodified()?;
    println!(r#"{{"dnd":"reject","case":"wrong_window","unchanged":true}}"#);
    for case in [
        "leave",
        "swap_identity",
        "mutate_paths",
        "release_elsewhere",
        "ctrl_released",
    ] {
        require!(invoke(t, enter, PRESS, pt, DROPEFFECT_COPY)? == DROPEFFECT_COPY);
        let mut destination = pt;
        let mut object = data;
        let mut keys = MK_CONTROL;
        match case {
            "leave" => unsafe { t.DragLeave() }.map_err(shell::error)?,
            "swap_identity" => object = &other,
            "mutate_paths" => {
                super::super::set_paths(data, std::slice::from_ref(pair.other()), source)?
            }
            "release_elsewhere" => destination = reg.ticket.start,
            _ => keys = MODIFIERKEYS_FLAGS(0),
        }
        require!(
            invoke(
                t,
                Event::Drop(Some(object)),
                keys,
                destination,
                DROPEFFECT_COPY
            )? == DROPEFFECT_NONE
        );
        unmodified()?;
        println!(r#"{{"dnd":"reject","case":"{case}","unchanged":true}}"#);
        if case == "mutate_paths" {
            require!(invoke(t, enter, PRESS, pt, DROPEFFECT_COPY)? == DROPEFFECT_NONE);
            super::super::set_paths(data, std::slice::from_ref(pair.source()), source)?;
        }
    }
    Ok(())
}

fn scenario(layout: &Layout, route: Route, cross: bool, abort: bool) -> AppResult<()> {
    let pair = Rc::new(Pair::new(route)?);
    let layer = Window::copy_pair(&pair, true)?;
    let peer = Window::copy_pair(&pair, false)?;
    let outgoing = route == Route::Out;
    let (source, dest) = if outgoing {
        (&layer, &peer)
    } else {
        (&peer, &layer)
    };
    let index = monitor(layout, icon(&layer, &pair.items(true)[0].source)?)?;
    let peer_index = if cross {
        (index + 1) % layout.monitors.len()
    } else {
        index
    };
    let area = layout.monitors[index].work;
    show(&layer, &peer, layout.monitors[peer_index].work)?;
    let start = icon(source, pair.source())?;
    let pt = match route {
        Route::Folder => icon(dest, &pair.target().source)?,
        Route::Blank | Route::Out => blank(dest, area, outgoing)?,
    };
    let from = monitor(layout, start)?;
    let to = monitor(layout, pt)?;
    require!((from != to) == cross);
    let sh = source.hwnd.0 as usize;
    let dh = dest.hwnd.0 as usize;
    println!(
        r#"{{"dnd":"points","route":"{route:?}","cross":{cross},"source_hwnd":{sh},"source_screen":{from},"source":[{},{}],"target_hwnd":{dh},"target_screen":{to},"target":[{},{}]}}"#,
        start.x, start.y, pt.x, pt.y
    );
    // A deliberately CF_HDROP-only offer makes passing the original
    // object to Sources::read/Drop unnecessary and mutation testable.
    let offered: IDataObject =
        unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)?;
    super::super::set_paths(&offered, std::slice::from_ref(pair.source()), source.hwnd)?;
    let reg = Registration::arm(&pair, source, start, dest, &offered)?;
    require!(reg.ticket.current(pt).is_some());
    let target = &reg.target;
    if !abort {
        cancel(&offered)?;
        pair.verify()?;
        require!(!reg.ticket.dispatched.get());
        println!(r#"{{"dnd":"cancel_loop","files_unchanged":true,"ticket_reused":true}}"#);
        let file_point = icon(dest, pair.other())?;
        require!(
            invoke(
                target,
                Event::Enter(Some(&offered)),
                PRESS,
                file_point,
                DROPEFFECT_COPY
            )? == DROPEFFECT_NONE
        );
        require!(!reg.ticket.dispatched.get());
        pair.verify()?;
        println!(r#"{{"dnd":"reject","case":"non_folder_item","unchanged":true}}"#);
        if !cross {
            negatives(&reg, &pair, &offered, pt)?;
        }
    }
    require!(
        invoke(
            target,
            Event::Enter(Some(&offered)),
            PRESS,
            pt,
            DROPEFFECT_COPY
        )? == DROPEFFECT_COPY
    );
    require!(invoke(target, Event::Over, PRESS, pt, DROPEFFECT_COPY)? == DROPEFFECT_COPY);
    require!(
        dest.state.borrow().desktop.frames().iter().any(|f| f.hot) == (route == Route::Folder)
    );
    let drop_event = Event::Drop(Some(&offered));
    if abort {
        reg.ticket.stop();
        let visible = Binding::read(dest.hwnd)?;
        require!(!visible.hidden && visible.registered && !visible.ready());
        println!(r#"{{"dnd":"revoke_control","hidden":false,"registered":true,"ready":false}}"#);
        require!(invoke(target, drop_event, MK_CONTROL, pt, DROPEFFECT_COPY)? == DROPEFFECT_NONE);
        require!(!reg.ticket.dispatched.get() && reg.ticket.hover.borrow().is_none());
        require!(!dest.state.borrow().desktop.frames().iter().any(|f| f.hot));
        let retained = target.clone();
        reg.checked_close()?;
        require!(!unsafe { IsWindowVisible(dest.hwnd) }.as_bool());
        require!(
            invoke(&retained, drop_event, MK_CONTROL, pt, DROPEFFECT_COPY)? == DROPEFFECT_NONE
        );
        pair.verify()?;
        println!(
            r#"{{"dnd":"abort_during_hover","expected":"deny","actual":"deny","unchanged":true,"status":"pass"}}"#
        );
        return Ok(());
    }
    let effect = invoke(target, drop_event, MK_CONTROL, pt, DROPEFFECT_COPY)?;
    require!(reg.ticket.dispatched.get() && effect == DROPEFFECT_COPY);
    require!(invoke(target, drop_event, MK_CONTROL, pt, DROPEFFECT_COPY)? == DROPEFFECT_NONE);
    require!(
        invoke(
            target,
            Event::Enter(Some(&offered)),
            PRESS,
            pt,
            DROPEFFECT_COPY
        )? == DROPEFFECT_NONE
    );
    require!(!dest.state.borrow().desktop.frames().iter().any(|f| f.hot));
    let mut pair = Rc::try_unwrap(pair).map_err(|_| "投放后仍持有样本引用")?;
    pair.confirm()?;
    for (app, is_layer) in [(&layer, true), (&peer, false)] {
        let before = app.state.borrow().sync_status().0;
        app.refresh_pair(&pair)?;
        let s = app.state.borrow();
        require!(s.items() == pair.items(is_layer) && s.sync_status().0 == before + 1);
        require!(s.desktop.frames().len() == s.items().len());
        for (id, item) in s.items().iter().enumerate() {
            require!(
                s.bind(id).valid()
                    && s.desktop.hit(center(s.desktop.icon_frame(id).icon)) == Some(id)
            );
            if item.source == pair.output() {
                require!(is_layer == (route == Route::Blank))
            }
        }
    }
    if route != Route::Folder {
        let copied = icon(dest, &pair.output())?;
        require!(reg.ticket.dest.hit(copied, &pair.output(), false).is_some());
    }
    if !cross && route == Route::Blank {
        let frame = layer.state.borrow_mut().canvas.dib.image();
        pair.record_frame(&frame)?;
    }
    let retained = target.clone();
    reg.checked_close()?;
    require!(
        invoke(
            &retained,
            Event::Enter(Some(&offered)),
            PRESS,
            pt,
            DROPEFFECT_COPY
        )? == DROPEFFECT_NONE
    );
    require!(unsafe { GetCapture() }.is_invalid());
    pair.verify()?;
    drop(layer);
    drop(peer);
    window::outcome(Ok(()))?;
    require!(
        !unsafe { IsWindow(Some(HWND(sh as _))) }.as_bool()
            && !unsafe { IsWindow(Some(HWND(dh as _))) }.as_bool()
    );
    println!(
        r#"{{"dnd":"scenario","route":"{route:?}","cross":{cross},"expected":"copy_once","actual":"copy_once","refresh":"verified_manifest_rebuild","watcher":false,"drop_cell_verified":false,"window_teardown":true,"status":"pass"}}"#
    );
    Ok(())
}

pub(crate) fn check() -> AppResult<()> {
    dnd::private()?;
    let layout = Layout::physical()?;
    println!(
        r#"{{"dnd":"scope","monitors":{},"transfer":"registered_callback_native_folder","physical_drag":false,"explorer":"not_tested","mount_restore":"not_tested"}}"#,
        layout.monitors.len()
    );
    scenario(&layout, Route::Folder, false, true)?;
    for cross in [false, true] {
        if cross && layout.monitors.len() < 2 {
            return Err(crate::check::input::NEEDS_SCREENS.into());
        }
        for route in [Route::Out, Route::Blank, Route::Folder] {
            if let Err(reason) = scenario(&layout, route, cross, false) {
                println!(
                    r#"{{"dnd":"scenario","route":"{route:?}","cross":{cross},"expected":"copy_once","status":"fail","reason":"see_stderr"}}"#
                );
                return Err(reason);
            }
        }
    }
    Ok(())
}

#[test]
fn exact_hdrop_name_only() {
    let expected = OsStr::new(r"D:\owned\one.txt");
    let mut bytes = vec![0; size_of::<DROPFILES>()];
    bytes[..4].copy_from_slice(&(size_of::<DROPFILES>() as u32).to_le_bytes());
    bytes[16] = 1;
    bytes.extend(
        expected
            .encode_wide()
            .chain([0, 0])
            .flat_map(u16::to_le_bytes),
    );
    assert!(matches_bytes(&bytes, expected));
    assert!(!matches_bytes(&bytes, OsStr::new(r"D:\owned\ONE.txt")));
    assert!(!matches_bytes(&bytes, OsStr::new(r"D:\owned\.\one.txt")));
    for end in 0..bytes.len() {
        assert!(!matches_bytes(&bytes[..end], expected));
    }
    let last = bytes.len() - 2;
    bytes[last] = b'2';
    bytes.extend([0, 0, 0, 0]);
    assert!(!matches_bytes(&bytes, expected));
    bytes[last] = 0;
    bytes[16] = 0;
    assert!(!matches_bytes(&bytes, expected));
    bytes[16] = 1;
    bytes[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(!matches_bytes(&bytes, expected));
}
