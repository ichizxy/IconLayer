//! Private STA only: real presenters and real selection receipts, fake provider.
use super::*;
use crate::menu::original::{Pick, Selection};
use presenter::Row;
use windows::core::{HRESULT, HSTRING, implement, w};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Plain,
    Anonymous,
    Paste,
    Duplicate,
    Withdraw,
    Ancestor,
    Cancel,
    New,
    Send,
    OpenWith,
    Reenter,
}
use Case::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Host {
    Native,
    Painted,
    Mirror,
    Branch,
}

#[derive(Default)]
struct Log {
    root: Cell<HMENU>,
    child: Cell<HMENU>,
    dynamic: RefCell<Vec<u32>>,
    events: RefCell<Vec<&'static str>>,
    calls: RefCell<Vec<(usize, u32)>>,
    reenter: RefCell<Option<Box<dyn FnOnce() -> bool>>>,
    rejected: Cell<bool>,
}

#[implement(IContextMenu2)]
struct Sample(Rc<Log>, Case, HWND, HSTRING);

impl IContextMenu_Impl for Sample_Impl {
    fn QueryContextMenu(&self, menu: HMENU, at: u32, first: u32, last: u32, flags: u32) -> HRESULT {
        if (at, first, last, flags) != (0, FIRST, LAST, CMF_EXTENDEDVERBS)
            || !self.0.root.replace(menu).is_invalid()
        {
            return E_INVALIDARG;
        }
        let fill = || unsafe {
            AppendMenuW(
                menu,
                if self.1 == Paste {
                    MF_GRAYED
                } else {
                    MF_STRING
                },
                5,
                if self.1 == Paste {
                    w!("粘贴")
                } else {
                    w!("测试命令")
                },
            )?;
            if self.1 == Duplicate {
                AppendMenuW(menu, MF_STRING, 5, w!("另一命令"))?;
            }
            let child = Popup(CreatePopupMenu()?);
            AppendMenuW(
                menu,
                MF_POPUP,
                child.0.0 as _,
                match self.1 {
                    New => w!("新建"),
                    OpenWith => w!("打开方式"),
                    _ => w!("发送到"),
                },
            )?;
            self.0.child.set(child.0);
            std::mem::forget(child); // attached: destroyed only with root
            windows::core::Result::Ok(())
        };
        fill().map_or_else(|e| e.code(), |_| HRESULT(9))
    }
    fn GetCommandString(
        &self,
        offset: usize,
        kind: u32,
        _: *const u32,
        value: PSTR,
        max: u32,
    ) -> windows::core::Result<()> {
        let verb = HSTRING::from(match (offset, self.1) {
            (4, Paste) => "paste",
            (4, Anonymous) => return Err(E_NOTIMPL.into()),
            (4, _) => "vendor.test",
            (7, _) => "vendor.child",
            (8, _) => "vendor.reopened",
            _ => return Err(E_NOTIMPL.into()),
        });
        if kind != GCS_VERBW || verb.len() >= max as usize {
            return Err(E_NOTIMPL.into());
        }
        unsafe { std::ptr::copy_nonoverlapping(verb.as_ptr(), value.0.cast(), verb.len() + 1) };
        Ok(())
    }
    fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        let i = unsafe { &*info.cast::<CMINVOKECOMMANDINFOEX>() };
        self.0
            .calls
            .borrow_mut()
            .push((i.lpVerb.0 as usize, i.fMask));
        if i.hwnd != self.2
            || i.lpDirectoryW.is_null()
            || unsafe { i.lpDirectoryW.as_wide() } != &self.3[..]
            || (i.ptInvoke.x, i.ptInvoke.y) != (58, 40)
            || !std::ptr::eq(i.lpVerbW.0.cast::<u8>(), i.lpVerb.0)
        {
            return Err(E_INVALIDARG.into());
        }
        if let Some(test) = self.0.reenter.take() {
            self.0.rejected.set(test());
        }
        Ok(())
    }
}

impl IContextMenu2_Impl for Sample_Impl {
    fn HandleMenuMsg(&self, msg: u32, w: WPARAM, _: LPARAM) -> windows::core::Result<()> {
        let m = HMENU(w.0 as _);
        let root = self.0.root.get();
        let child = self.0.child.get();
        let event = unsafe {
            match msg {
                WM_INITMENUPOPUP if m == root => {
                    if GetMenuItemCount(Some(child)) != 0 {
                        return Err(E_INVALIDARG.into());
                    }
                    if self.1 == Paste {
                        let _ = EnableMenuItem(root, 5, MF_ENABLED);
                    }
                    "root+"
                }
                WM_INITMENUPOPUP if m == child => {
                    let id = 8 + self.0.dynamic.borrow().len() as u32;
                    AppendMenuW(
                        child,
                        MF_STRING,
                        id as usize,
                        if id == 8 {
                            w!("测试目标")
                        } else {
                            w!("新目标")
                        },
                    )?;
                    self.0.dynamic.borrow_mut().push(id);
                    "child+"
                }
                WM_UNINITMENUPOPUP if m == child => {
                    match self.1 {
                        Withdraw => {
                            let _ = EnableMenuItem(child, 8, MF_GRAYED);
                        }
                        Ancestor => {
                            let _ = EnableMenuItem(root, 1, MF_BYPOSITION | MF_GRAYED);
                        }
                        _ => RemoveMenu(child, 0, MF_BYPOSITION)?,
                    }
                    "child-"
                }
                WM_UNINITMENUPOPUP if m == root => "root-",
                _ => return Ok(()),
            }
        };
        self.0.events.borrow_mut().push(event);
        Ok(())
    }
}

fn row(menu: HMENU, pos: u32) -> AppResult<Row> {
    let mut label = [0; 80];
    let n = unsafe { GetMenuStringW(menu, pos, Some(&mut label), MF_BYPOSITION) };
    let state = unsafe { GetMenuState(menu, pos, MF_BYPOSITION) };
    if n <= 0 || state == u32::MAX {
        return Err("替身菜单行无效".into());
    }
    Ok(Row {
        label: String::from_utf16_lossy(&label[..n as usize]),
        enabled: state & MF_GRAYED.0 == 0,
        command: Some(pos as usize),
        ..Default::default()
    })
}

fn run(req: &Request<'_>, png: &Path, case: Case, host: Host, attempt: usize) -> AppResult<()> {
    let cancel = case == Cancel || (host == Host::Branch && attempt == 0);
    let reopen = host != Host::Branch && attempt > 0;
    let inject_old = attempt == 2;
    let log = Rc::new(Log::default());
    let context: IContextMenu2 = Sample(
        log.clone(),
        case,
        req.owner,
        HSTRING::from(req.dir.source.as_os_str()),
    )
    .into();
    let native = Rc::new(Native::query(req, context.cast().map_err(error)?)?);
    let root = log.root.get();
    let child = log.child.get();
    let branch = matches!(case, New | Send | OpenWith | Ancestor | Withdraw);
    let path: &[usize] = if cancel {
        &[]
    } else if branch {
        &[1, 0]
    } else {
        &[0]
    };
    let route = Rc::new(Routing {
        local: None,
        owner: req.owner,
        provider: Provider::new(&native.context),
        group: None,
        submenu: None,
        original: Some(Selection::new(&native, None)?),
        layout: None,
        filter: RefCell::default(),
        failure: RefCell::default(),
    });
    let selection = route.original.as_ref().unwrap();
    let before = row(root, 0)?.enabled;
    let owner = req.owner;
    let id = if host == Host::Native {
        grouped::drive_popup(owner, path, png, cancel, reopen, || {
            Ok(route.track(root, req.at))
        })?
    } else {
        let _restore = RestoreRoute(ROUTE.replace(Some(route.clone())));
        let notify = |menu: HMENU, msg, pos| {
            let _restore = RestoreRoute(ROUTE.replace(Some(route.clone())));
            forward(owner, msg, WPARAM(menu.0 as _), LPARAM(pos)).ok_or("菜单通知失败")
        };
        notify(root, WM_INITMENUPOPUP, 0)?;
        let chosen = if host == Host::Branch {
            grouped::drive_popup(
                owner,
                if cancel { &[] } else { &[0] },
                png,
                cancel,
                false,
                || Ok(route.track(child, req.at)),
            )?
        } else {
            let root_id = unsafe { GetMenuItemID(root, 0) };
            let child_id = Cell::new(None);
            let mut rows = vec![row(root, 0)?];
            if case == Duplicate {
                rows.push(row(root, 1)?);
            }
            let mut parent = row(root, rows.len() as u32)?;
            parent.command = None;
            parent.lazy = Some(1);
            // Only a keyboard path for exercise_lazy. The page actually
            // displayed and selected comes from the provider callback.
            parent.folder = true;
            parent.children.push(Row {
                command: Some(2),
                enabled: true,
                ..Default::default()
            });
            rows.push(parent);
            let active = Cell::new(false);
            let generation = Cell::new(1usize);
            let load = |_| {
                if active.get() {
                    return Err("旧页未释放".into());
                }
                generation.set(generation.get() + 1);
                notify(child, WM_INITMENUPOPUP, 1)?;
                active.set(true);
                child_id.set(Some(unsafe { GetMenuItemID(child, 0) }));
                Ok(vec![Row {
                    command: Some(generation.get()),
                    ..row(child, 0)?
                }])
            };
            let close = |_| {
                if active.replace(false) {
                    notify(child, WM_UNINITMENUPOPUP, 0)?;
                }
                Ok(())
            };
            let style = presenter::Style::for_mode(req.mode).ok_or("缺少自绘主题")?;
            let valid = || req.dir.validate().is_ok();
            let result = if host == Host::Mirror {
                let _pause = RestoreRoute(ROUTE.take());
                grouped::drive_popup(owner, path, png, cancel, reopen, || {
                    mirror::show_session(owner, req.at, &rows, &load, &close)
                })?
            } else if reopen {
                presenter::exercise_reopen(
                    owner,
                    req.at,
                    &rows,
                    style,
                    &valid,
                    png,
                    (&load, &close),
                )?
            } else {
                presenter::exercise_lazy(
                    owner,
                    req.at,
                    &rows,
                    style,
                    &valid,
                    (!cancel).then_some(if branch { 2 } else { 0 }),
                    png,
                    &load,
                )?
            };
            let selected = match result {
                None => 0,
                Some(token) => {
                    let (menu, id) = match token {
                        n if active.get() && n == generation.get() => {
                            (child, child_id.get().ok_or("缺少动态绑定")?)
                        }
                        0 => (root, root_id),
                        _ => return Err("未绑定的选择".into()),
                    };
                    selection.selected(WPARAM(id as _), LPARAM(menu.0 as _));
                    id
                }
            };
            close(1)?;
            selected
        };
        notify(root, WM_UNINITMENUPOPUP, 0)?;
        chosen
    };
    let events = log.events.take();
    let dynamic = log.dynamic.take();
    let cached = reopen && dynamic == [8];
    let expected: &[_] = if reopen {
        &["root+", "child+", "child-", "child+", "child-", "root-"]
    } else if branch {
        &["root+", "child+", "child-", "root-"]
    } else {
        &["root+", "root-"]
    };
    let after = row(root, 0)?.enabled;
    let ids: &[u32] = if reopen {
        &[8, 9]
    } else if branch {
        &[8]
    } else {
        &[]
    };
    if events != expected
        || dynamic != ids
        || before != (case != Paste)
        || !after
        || id
            != if cancel {
                0
            } else if reopen {
                9
            } else if branch {
                8
            } else {
                5
            }
        || unsafe { GetFocus() } != owner
        || ROUTE.with_borrow(Option::is_some)
    {
        return Err(format!(
            "展示或焦点异常 id={id} events={events:?} enabled={before}->{after}"
        ));
    }
    req.dir.validate()?;
    let reject = inject_old || matches!(case, Duplicate | Ancestor | Withdraw);
    let candidate = if inject_old { 8 } else { id };
    if id != 0 {
        match selection.resolve(&native, candidate) {
            Err(_) if reject => (),
            Ok(Pick::Shell(command)) if !reject => {
                command.verify(&native)?;
                if case == Reenter {
                    let weak = Rc::downgrade(&native);
                    let r = Rc::downgrade(&route);
                    log.reenter.replace(Some(Box::new(move || {
                        r.upgrade()
                            .unwrap()
                            .original
                            .as_ref()
                            .unwrap()
                            .resolve(&weak.upgrade().unwrap(), id)
                            .is_err()
                    })));
                }
                req.popup_verb(&native, owner, command.offset)
                    .invoke()
                    .map_err(error)?;
            }
            Err(e) => return Err(e),
            _ => return Err("选择未被正确拒绝".into()),
        }
        selection.selected(WPARAM(id as _), LPARAM(root.0 as _));
        if selection.resolve(&native, id).is_ok() {
            return Err("迟到选择被重复接受".into());
        }
    }
    let calls = log.calls.take();
    let wanted = if cancel || reject {
        vec![]
    } else {
        vec![(
            if reopen {
                8
            } else if branch {
                7
            } else {
                4
            },
            SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
        )]
    };
    drop(route);
    drop(native);
    if calls != wanted
        || log.rejected.get() != (case == Reenter)
        || unsafe { IsMenu(root).as_bool() || IsMenu(child).as_bool() }
    {
        return Err(format!("派发或释放异常 calls={calls:?}"));
    }
    let calls: Vec<_> = calls
        .into_iter()
        .map(|(offset, mask)| [offset, mask as usize])
        .collect();
    println!(
        r#"{{"session":"{case:?}","host":"{host:?}","events":{events:?},"enabled":[{before},{after}],"id":{id},"candidate":{candidate},"reopen":{reopen},"dynamic":{dynamic:?},"cached":{cached},"cancel":{cancel},"rejected":{reject},"offset_mask":{calls:?},"reentry_blocked":{}}}"#,
        log.rejected.get()
    );
    Ok(())
}

pub(crate) fn session_experiment() -> AppResult<()> {
    if !crate::session::isolated() {
        return Err("仅限私有 STA".into());
    }
    let dir = crate::fixture::fresh_dir("menu-session")?;
    let window = crate::window::Window::new(
        vec![crate::Item {
            name: crate::fixture::MISSING_NAME.into(),
            source: dir.join(crate::fixture::MISSING_NAME).into(),
        }],
        false,
    )?;
    let owner = window.hwnd;
    unsafe {
        let _ = ShowWindow(owner, SW_SHOWNORMAL);
        if !IsWindowVisible(owner).as_bool() {
            let _ = ShowWindow(owner, SW_SHOWNORMAL);
        }
        let _ = SetFocus(Some(owner));
    }
    let target = Bound::directory(&crate::fixture::fresh_dir("menu-target")?)?;
    for case in [
        Plain, Anonymous, Paste, Duplicate, Withdraw, Ancestor, Cancel, Reenter, New, Send,
        OpenWith,
    ] {
        for host in [Host::Native, Host::Painted, Host::Mirror, Host::Branch] {
            let special = matches!(case, New | Send | OpenWith);
            if host == Host::Branch && !special {
                continue;
            }
            let req = Request {
                owner,
                at: POINT { x: 58, y: 40 },
                items: &[],
                dir: &target,
                layer: false,
                mode: if matches!(host, Host::Painted | Host::Mirror) {
                    Mode::Builtin
                } else {
                    Mode::Native
                },
                keys: Mods {
                    ctrl: false,
                    shift: true,
                },
            };
            let attempts = if !special {
                1
            } else if host != Host::Branch {
                3
            } else {
                2
            };
            for attempt in 0..attempts {
                let name = format!("{case:?}-{host:?}-{attempt}");
                run(&req, &dir.join(format!("{name}.png")), case, host, attempt)
                    .map_err(|e| format!("{name}: {e}"))?;
            }
        }
    }
    Ok(())
}
