//! A keyboard command owns a fresh provider, not a replay of a popup.
use super::*;
use crate::operations::{Command, Operations};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

pub(crate) fn clipboard_verb(
    owner: HWND,
    dialog_owner: HWND,
    operations: &Operations,
    request: &crate::command::Request<'_>,
    validate: &dyn Fn() -> HostResult<()>,
    check_target: &dyn Fn() -> HostResult<()>,
) -> HostResult<()> {
    if !operations.live() || crate::session::isolated() {
        return Err("受限窗口不支持桌面剪贴板".into());
    }
    let name = match (request.action, request.items) {
        (Action::File(Command::Copy), [_, ..]) => "copy",
        (Action::File(Command::Cut), [_, ..]) => "cut",
        (Action::File(Command::Paste), []) => "paste",
        _ => return Err("剪贴板命令目标无效".into()),
    };
    let req = Request {
        owner,
        dir: request.dir,
        items: request.items,
        layer: true,
        at: POINT::default(),
        keys: Mods::default(),
        mode: Mode::Native,
    };
    validate()?;
    let native = Native::query_original(&req, false, None, &mut Report::default(), validate)?;
    validate()?;
    invoke(
        &native,
        dialog_owner,
        &req,
        name,
        validate,
        check_target,
        operations,
    )
}

fn invoke(
    native: &Native,
    owner: HWND,
    req: &Request<'_>,
    name: &str,
    validate: &dyn Fn() -> HostResult<()>,
    check_target: &dyn Fn() -> HostResult<()>,
    operations: &Operations,
) -> HostResult<()> {
    let provider = Provider::new(&native.context);
    let root = native.popup.0;
    let w = WPARAM(root.0 as _);
    // Let the provider refresh root command states without ever opening
    // children or asking the application for a clipboard offer.
    provider.message(WM_INITMENUPOPUP, w, LPARAM(0));
    let result = (|| {
        let candidates = || -> AppResult<Vec<_>> {
            let mut ids: Vec<_> = layout::ids(root)?
                .into_iter()
                .filter_map(|id| native.offset(id).ok().map(|offset| (id, offset)))
                .collect();
            ids.sort_unstable();
            Ok(ids)
        };
        let ids = candidates()?;
        let unique = || -> AppResult<_> {
            let mut matches = ids.iter().copied().filter(|&(_, offset)| {
                catalog::canonical(&native.context, offset).as_deref() == Some(name)
            });
            let first = matches.next().ok_or("系统未提供此剪贴板命令")?;
            if matches.next().is_some() {
                return Err("系统剪贴板命令不可用或无法唯一识别".into());
            }
            Ok(first)
        };
        let (id, offset) = unique()?;
        native.verify_desktop()?;
        validate()?;
        // A provider may change verbs without changing any IDs. Rebind
        // after validation, then check the target after the COM callbacks.
        if candidates()? != ids || unique()? != (id, offset) {
            return Err("系统剪贴板命令已改变".into());
        }
        check_target()?;
        if candidates()? != ids || !layout::root_leaf(root, id)? {
            return Err("系统剪贴板命令已改变".into());
        }
        let verb = Verb {
            context: &native.context,
            offset,
            owner,
            origin: Origin::Keyboard {
                background: req.items.is_empty().then_some(req.dir),
            },
        };
        let before = if operations.live() && name != "paste" {
            unsafe { GetClipboardSequenceNumber() }
        } else {
            0
        };
        let result = shell::Invocation::from_result(verb.invoke());
        operations.observe_shell(
            Some(name),
            req.items,
            before,
            result == Ok(shell::Invocation::Dispatched),
        );
        result.map(|_| ()).map_err(HostError::from)
    })();
    provider.message(WM_UNINITMENUPOPUP, w, LPARAM(0));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows::core::{HRESULT, HSTRING, PSTR, implement, w};

    #[derive(Default)]
    struct Trace {
        calls: Cell<u32>,
        init: Cell<u32>,
        close: Cell<u32>,
        offset: Cell<usize>,
        replaced: Cell<bool>,
        duplicate: Cell<bool>,
        directory: RefCell<Option<String>>,
    }

    #[implement(IContextMenu2)]
    struct Fixture {
        trace: Rc<Trace>,
        name: &'static str,
        disabled: bool,
    }

    impl IContextMenu_Impl for Fixture_Impl {
        fn QueryContextMenu(&self, menu: HMENU, _: u32, first: u32, _: u32, _: u32) -> HRESULT {
            unsafe {
                for i in 0..=1 {
                    let state = if (self.disabled || self.name == "paste") && i == 1 {
                        MF_GRAYED
                    } else {
                        MF_STRING
                    };
                    if let Err(e) = AppendMenuW(menu, state, (first + i) as usize, w!("复制")) {
                        return e.code();
                    }
                }
            }
            HRESULT(2)
        }

        fn GetCommandString(
            &self,
            offset: usize,
            kind: u32,
            _: *const u32,
            dst: PSTR,
            count: u32,
        ) -> windows::core::Result<()> {
            if kind != GCS_VERBW || offset == 0 && !self.trace.duplicate.get() {
                return Err(E_NOTIMPL.into());
            }
            let name = HSTRING::from(if self.trace.replaced.get() && offset == 1 {
                "delete"
            } else {
                self.name
            });
            if name.len() >= count as usize {
                return Err(E_INVALIDARG.into());
            }
            unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), dst.0.cast(), name.len() + 1) };
            Ok(())
        }

        fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
            let info = unsafe { &*info.cast::<CMINVOKECOMMANDINFOEX>() };
            self.trace.calls.set(self.trace.calls.get() + 1);
            self.trace.offset.set(info.lpVerbW.0 as usize);
            self.trace.directory.replace(
                (!info.lpDirectoryW.is_null())
                    .then(|| unsafe { info.lpDirectoryW.to_string() }.unwrap()),
            );
            // Failure is terminal; the caller may not retry via an app transfer.
            if self.name == "cut" {
                return Err(E_FAIL.into());
            }
            Ok(())
        }
    }

    impl IContextMenu2_Impl for Fixture_Impl {
        fn HandleMenuMsg(&self, msg: u32, w: WPARAM, _: LPARAM) -> windows::core::Result<()> {
            if msg == WM_INITMENUPOPUP && self.name == "paste" && !self.disabled {
                let _ = unsafe { EnableMenuItem(HMENU(w.0 as _), 1, MF_BYPOSITION | MF_ENABLED) };
            }
            let count = match msg {
                WM_INITMENUPOPUP => &self.trace.init,
                WM_UNINITMENUPOPUP => &self.trace.close,
                _ => return Err(E_NOTIMPL.into()),
            };
            count.set(count.get() + 1);
            Ok(())
        }
    }

    #[test]
    fn shortcut_uses_only_the_current_provider_and_never_replays() -> AppResult<()> {
        crate::check::menus::private(|| {
            let dir = Bound::item("测试 目录".into(), None);
            let ops = Operations::new(HWND::default(), false)?;
            assert!(!ops.available(Command::Paste, &[], &dir));
            use Case::*;
            enum Case {
                Normal,
                Duplicate,
                Disabled,
                Stale,
                Revoked,
                Replaced,
                LateDuplicate,
                Relocated,
            }
            for (name, case, calls) in [
                ("paste", Normal, 1),
                ("copy", Normal, 1),
                ("cut", Normal, 1),
                ("paste", Duplicate, 0),
                ("paste", Disabled, 0),
                ("copy", Stale, 0),
                ("paste", Revoked, 0),
                ("paste", Replaced, 0),
                ("paste", LateDuplicate, 0),
                ("paste", Relocated, 0),
            ] {
                let trace = Rc::new(Trace::default());
                trace.duplicate.set(matches!(case, Duplicate));
                let items = if name == "paste" {
                    &[][..]
                } else {
                    std::slice::from_ref(&dir)
                };
                let req = Request {
                    owner: HWND::default(),
                    dir: &dir,
                    items,
                    layer: true,
                    at: POINT::default(),
                    keys: Mods::default(),
                    mode: Mode::Native,
                };
                let context = Fixture {
                    trace: trace.clone(),
                    name,
                    disabled: matches!(case, Disabled),
                };
                let context: IContextMenu2 = context.into();
                let native = Native::query(&req, context.into())?;
                let validate = || {
                    if matches!(case, Stale) {
                        return Err("失效".into());
                    }
                    if matches!(case, Revoked) {
                        let _ =
                            unsafe { EnableMenuItem(native.popup.0, 1, MF_BYPOSITION | MF_GRAYED) };
                    }
                    trace.replaced.set(matches!(case, Replaced | Relocated));
                    trace
                        .duplicate
                        .set(matches!(case, LateDuplicate | Relocated));
                    Ok(())
                };
                let result = invoke(
                    &native,
                    HWND_MESSAGE,
                    &req,
                    name,
                    &validate,
                    &|| Ok(()),
                    &ops,
                );
                assert_eq!(result.is_ok(), calls == 1 && name != "cut");
                assert_eq!(
                    (trace.calls.get(), trace.init.get(), trace.close.get()),
                    (calls, 1, 1)
                );
                if calls == 1 {
                    assert_eq!(trace.offset.get(), 1);
                    assert_eq!(
                        trace.directory.take().as_deref(),
                        (name == "paste").then_some("测试 目录")
                    );
                }
            }
            Ok(())
        })
    }
}
