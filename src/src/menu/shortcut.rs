//! A keyboard command owns a fresh provider, not a replay of a popup.
use super::*;
use crate::operations::{Command, Operations};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

pub(crate) fn clipboard_verb(
    owner: HWND,
    dialog_owner: HWND,
    operations: &Operations,
    dir: &Bound,
    items: &[Bound],
    command: Command,
    validate: &dyn Fn() -> AppResult<()>,
) -> AppResult<()> {
    if !operations.live() || crate::check::isolated() {
        return Err("受限窗口不支持桌面剪贴板".into());
    }
    let name = match (command, items) {
        (Command::Copy, [_, ..]) => "copy",
        (Command::Cut, [_, ..]) => "cut",
        (Command::Paste, []) => "paste",
        _ => return Err("剪贴板命令目标无效".into()),
    };
    let req = Request {
        owner,
        dir,
        items,
        layer: true,
        at: POINT::default(),
        keys: Mods::default(),
        mode: Mode::Native,
    };
    validate()?;
    let native = Native::query_original(&req, false, None, &mut Report::default(), validate)?;
    validate()?;
    invoke(&native, dialog_owner, &req, name, validate, operations)
}

fn invoke(
    native: &Native,
    owner: HWND,
    req: &Request<'_>,
    name: &str,
    validate: &dyn Fn() -> AppResult<()>,
    operations: &Operations,
) -> AppResult<()> {
    let provider = Provider::new(&native.context);
    let root = native.popup.0;
    let w = WPARAM(root.0 as _);
    // Let the provider refresh root command states without ever opening
    // children or asking the application for a clipboard offer.
    provider.message(WM_INITMENUPOPUP, w, LPARAM(0));
    let result = (|| {
        let mut matches = layout::ids(root)?.into_iter().filter_map(|id| {
            let offset = native.offset(id).ok()?;
            (catalog::canonical(&native.context, offset).as_deref() == Some(name))
                .then_some((id, offset))
        });
        let Some((id, offset)) = matches.next() else {
            return Err("系统未提供此剪贴板命令".into());
        };
        if matches.next().is_some()
            || catalog::canonical(&native.context, offset).as_deref() != Some(name)
            || !layout::root_leaf(root, id)?
        {
            return Err("系统剪贴板命令不可用或无法唯一识别".into());
        }
        native.verify_desktop()?;
        validate()?;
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
        result.map(|_| ())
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
        directory: RefCell<Option<String>>,
    }

    #[implement(IContextMenu2)]
    struct Fixture {
        trace: Rc<Trace>,
        name: &'static str,
        duplicate: bool,
        disabled: bool,
    }

    impl IContextMenu_Impl for Fixture_Impl {
        fn QueryContextMenu(&self, menu: HMENU, _: u32, first: u32, _: u32, _: u32) -> HRESULT {
            unsafe {
                for i in 0..=1 {
                    let state = if self.disabled && i == 1 {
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
            if kind != GCS_VERBW || offset == 0 && !self.duplicate {
                return Err(E_NOTIMPL.into());
            }
            let name = HSTRING::from(self.name);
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
        fn HandleMenuMsg(&self, msg: u32, _: WPARAM, _: LPARAM) -> windows::core::Result<()> {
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
            for (name, duplicate, disabled, stale, calls) in [
                ("paste", false, false, false, 1),
                ("copy", false, false, false, 1),
                ("cut", false, false, false, 1),
                ("paste", true, false, false, 0),
                ("paste", false, true, false, 0),
                ("copy", false, false, true, 0),
            ] {
                let trace = Rc::new(Trace::default());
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
                    duplicate,
                    disabled,
                };
                let context: IContextMenu2 = context.into();
                let native = Native::query(&req, context.into())?;
                let validate = || if stale { Err("失效".into()) } else { Ok(()) };
                let result = invoke(&native, HWND_MESSAGE, &req, name, &validate, &ops);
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
