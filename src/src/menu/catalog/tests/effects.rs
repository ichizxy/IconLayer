//! Private, non-input desktop. Real popup selection and COM invocation, but
//! the extension and its selection binding are local to the test process.
use super::*;
use std::{fs, io, path::Path};
use windows::core::Result as ComResult;

#[derive(Default)]
struct Trace {
    first: Cell<u32>,
    outer: Cell<HMENU>,
    inner: Cell<HMENU>,
    opens: Cell<u32>,
    closes: Cell<u32>,
    calls: Cell<u32>,
    offset: Cell<u32>,
}

#[implement(IContextMenu3)]
struct Export {
    trace: Rc<Trace>,
    owner: HWND,
    selection: Vec<Bound>,
    destination: Bound,
}

impl IContextMenu_Impl for Export_Impl {
    fn QueryContextMenu(
        &self,
        root: HMENU,
        pos: u32,
        first: u32,
        last: u32,
        flags: u32,
    ) -> HRESULT {
        if pos != 0
            || first + 3 > last
            || flags != CMF_ITEMMENU
            || self.trace.first.replace(first) != 0
        {
            return E_INVALIDARG;
        }
        let populate = || unsafe {
            let outer = Popup(CreatePopupMenu()?);
            AppendMenuW(root, MF_POPUP, outer.0.0 as _, w!("样本工具"))?;
            self.trace.outer.set(outer.0);
            std::mem::forget(outer); // now owned by root
            let info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID,
                wID: first,
                ..Default::default()
            };
            SetMenuItemInfoW(root, pos, true, &info)
        };
        populate().map_or_else(|e| e.code(), |_| HRESULT(4))
    }

    fn GetCommandString(
        &self,
        offset: usize,
        kind: u32,
        _: *const u32,
        value: PSTR,
        max: u32,
    ) -> ComResult<()> {
        // Only the outer branch can be organized. Neither leaf has a verb.
        let verb = w!("fixture.export");
        if offset != 0 || kind != GCS_VERBW || value.is_null() {
            return Err(E_NOTIMPL.into());
        }
        unsafe {
            let len = verb.len() + 1;
            if len > max as usize {
                return Err(E_INVALIDARG.into());
            }
            std::ptr::copy_nonoverlapping(verb.as_ptr(), value.0.cast(), len);
        }
        Ok(())
    }

    fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> ComResult<()> {
        let t = &self.trace;
        t.calls.set(t.calls.get() + 1);
        if info.is_null()
            || unsafe { (*info).cbSize } as usize != size_of::<CMINVOKECOMMANDINFOEX>()
        {
            return Err(E_INVALIDARG.into());
        }
        let info = unsafe { &*info.cast::<CMINVOKECOMMANDINFOEX>() };
        let expected = t.offset.get() as usize;
        if t.calls.get() != 1
            || expected == 0
            || info.hwnd != self.owner
            || info.lpVerb.0 as usize != expected
            || info.lpVerbW.0 as usize != expected
            || !info.lpDirectoryW.is_null()
        {
            return Err(E_INVALIDARG.into());
        }
        let _pin = self.destination.lock_directory().map_err(|_| E_FAIL)?;
        for item in &self.selection {
            item.validate().map_err(|_| E_FAIL)?;
            let source = Path::new(&item.source);
            let dest =
                Path::new(&self.destination.source).join(source.file_name().ok_or(E_INVALIDARG)?);
            let mut input = fs::File::open(source).map_err(|_| E_FAIL)?;
            let mut output = fs::File::create_new(dest).map_err(|_| E_FAIL)?;
            io::copy(&mut input, &mut output).map_err(|_| E_FAIL)?;
        }
        Ok(())
    }
}

impl IContextMenu2_Impl for Export_Impl {
    fn HandleMenuMsg(&self, msg: u32, w: WPARAM, _: LPARAM) -> ComResult<()> {
        let t = &self.trace;
        let menu = HMENU(w.0 as _);
        match msg {
            WM_INITMENUPOPUP if menu == t.outer.get() && t.inner.get().is_invalid() => unsafe {
                let inner = Popup(CreatePopupMenu()?);
                AppendMenuW(menu, MF_POPUP, inner.0.0 as _, w!("导出到"))?;
                t.inner.set(inner.0);
                std::mem::forget(inner);
            },
            WM_INITMENUPOPUP if menu == t.inner.get() => unsafe {
                // Identical captions; re-opening replaces only the second slot
                // with a newly issued offset. The first slot is a decoy.
                let first = t.first.get();
                let offset = 2 + t.opens.get();
                if offset > 3 {
                    return Err(E_UNEXPECTED.into());
                }
                if t.opens.get() == 0 {
                    AppendMenuW(menu, MF_STRING, (first + 1) as _, w!("导出样本"))?;
                } else {
                    DeleteMenu(menu, 1, MF_BYPOSITION)?;
                }
                AppendMenuW(menu, MF_STRING, (first + offset) as _, w!("导出样本"))?;
                t.offset.set(offset);
                t.opens.set(t.opens.get() + 1);
            },
            WM_UNINITMENUPOPUP if menu == t.inner.get() => t.closes.set(t.closes.get() + 1),
            _ => return Err(E_NOTIMPL.into()),
        }
        Ok(())
    }
}

impl IContextMenu3_Impl for Export_Impl {
    fn HandleMenuMsg2(
        &self,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        result: *mut LRESULT,
    ) -> ComResult<()> {
        self.HandleMenuMsg(msg, w, l)?;
        if !result.is_null() {
            unsafe { *result = LRESULT(0) };
        }
        Ok(())
    }
}

fn choose(
    req: &Request<'_>,
    shell: &Native,
    organize: bool,
    reopen: bool,
    out: &Path,
) -> AppResult<original::Pick> {
    let validate = || req.items.iter().try_for_each(Bound::validate);
    let cancel = out.join("cancel");
    let select = out.join("select");
    if req.mode == Mode::Native && !organize {
        let show = || {
            shell
                .track_original(req, None, &validate, &mut Report::default())
                .map_err(String::from)
        };
        if reopen {
            assert!(probe::grouped::drive(req.owner, &[0, 0], &cancel, show)?.is_none());
        }
        return probe::grouped::drive(req.owner, &[0, 0, 1], &select, show)?
            .ok_or_else(|| "原始菜单未返回选择".into());
    }
    let policy = files::Policy::shell(Arrangement::default());
    let mut list = Catalog::session(req, shell, &policy)?;
    let rows = std::mem::take(&mut list.rows);
    let (mut path, outer) = if organize {
        let i = rows.iter().position(|r| r.folder).ok_or("缺少整理分组")?;
        assert_eq!(rows[i].children.len(), 1);
        (vec![i, 0], rows[i].children[0].lazy)
    } else {
        assert!(!rows.iter().any(|r| r.folder));
        (vec![0], rows[0].lazy)
    };
    let outer = outer.ok_or("扩展分支未保留")?;
    path.push(0);
    let show = |list: &mut Catalog, positions: &[usize], png: &Path| {
        let source = RefCell::new(list);
        let load = |page| source.borrow_mut().load(page, req, shell, &policy);
        if req.mode == Mode::Native {
            let close = |page| source.borrow_mut().close(page);
            probe::grouped::drive(req.owner, positions, png, || {
                mirror::show_session(req.owner, req.at, &rows, &load, &close)
            })
        } else {
            presenter::management::grouped(req, &rows, positions, png, &load)
        }
    };
    if reopen {
        assert!(show(&mut list, &path, &cancel)?.is_none());
        list.close(outer)?;
    }
    path.push(1);
    let token = show(&mut list, &path, &select)?.ok_or("未选中扩展命令")?;
    list.finish(shell, token)
}

fn exercise(req: &Request<'_>, organize: bool, revoke: bool, out: &Path) -> AppResult<()> {
    let destination = out.join("result");
    fs::create_dir(&destination).map_err(|e| e.to_string())?;
    let trace = Rc::new(Trace::default());
    let provider: IContextMenu3 = Export {
        trace: trace.clone(),
        owner: req.owner,
        selection: req.items.to_vec(),
        destination: Bound::directory(&destination)?,
    }
    .into();
    let shell = Native::query(req, provider.cast().map_err(error)?)?;
    drop(provider);
    let scope = visibility::scope(req.items);
    let session = Session::new(false, false);
    let mut prefs = session.current();
    let top = visibility::identify(scope, &visibility::Path::root(req.items), &entries(&shell)?);
    let key = &top[0].as_ref().unwrap().key;
    let roots = std::slice::from_ref(key);
    let folder = prefs.create_folder(scope, roots, None, "常用工具")?;
    prefs.move_node(scope, roots, key, Some(&folder), None)?;
    prefs.menu_organization = organize;
    session.commit(prefs)?;
    let pick = session.in_menu(|| choose(req, &shell, organize, !revoke, out))?;
    let original::Pick::Shell(selected) = &pick else {
        panic!("扩展命令被截获");
    };
    assert_eq!(selected.verb, None);
    assert_eq!(selected.offset, trace.offset.get());
    let opens = if revoke { 1 } else { 2 };
    assert_eq!((trace.opens.get(), trace.closes.get()), (opens, opens));
    assert_eq!(trace.calls.get(), 0);
    if revoke {
        // Revoke on the original HMENU *after* successful UI selection.
        let previous = unsafe { EnableMenuItem(trace.inner.get(), 1, MF_BYPOSITION | MF_GRAYED) };
        assert_eq!(previous.0, 0);
    }
    let mut report = Report::default();
    let result = req.finish_session(
        shell,
        Some(pick),
        crate::menu::original::CommandHost {
            dialog_owner: req.owner,
            operations: &Operations::new(req.owner, false)?,
            arrangement: &Arrangement::default(),
        },
        &|| req.items.iter().try_for_each(Bound::validate),
        |_, _| panic!("扩展命令不可回退至应用"),
        &mut report,
    );
    let count = fs::read_dir(&destination)
        .map_err(|e| e.to_string())?
        .count();
    if revoke {
        assert!(result.is_err());
        assert_eq!((report.count, trace.calls.get(), count), (0, 0, 0));
    } else {
        result?;
        assert_eq!((report.count, trace.calls.get(), count), (1, 1, 2));
        assert_eq!(report.dispatch_owner, "shell");
        assert!(!report.cancelled);
        for (name, bytes) in SAMPLES {
            assert_eq!(
                fs::read(destination.join(name)).map_err(|e| e.to_string())?,
                bytes
            );
        }
    }
    println!(
        "test-provider {:?} organize={organize} revoke={revoke} opens={opens} calls={} files={count}",
        req.mode,
        trace.calls.get()
    );
    Ok(())
}

const SAMPLES: [(&str, &[u8]); 2] = [("甲 & 1.bin", b"first\0\xff"), ("乙 2.bin", b"second\r\n")];

fn matrix(cross: bool) -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        shellcheck::with_owner("ExportEffects", |owner| {
            let root = crate::fixture::fresh_dir("provider-files")?;
            let dir = Bound::directory(&root)?;
            let _pin = dir.lock_directory()?;
            let other = root.join("另一目录");
            fs::create_dir(&other).map_err(|e| e.to_string())?;
            let mut items = Vec::new();
            for (i, (name, bytes)) in SAMPLES.into_iter().enumerate() {
                let parent = if cross && i == 1 { &other } else { &root };
                let path = parent.join(name);
                fs::write(&path, bytes).map_err(|e| e.to_string())?;
                items.push(Bound::capture(&path)?);
            }
            for mode in [Mode::Native, Mode::Custom] {
                let req = Request {
                    owner,
                    mode,
                    items: &items,
                    at: POINT { x: 64, y: 60 },
                    ..request(&dir)
                };
                for organize in [false, true] {
                    for revoke in [false, true] {
                        let out = root.join(format!("{mode:?}-{organize}-{revoke}"));
                        fs::create_dir(&out).map_err(|e| e.to_string())?;
                        exercise(&req, organize, revoke, &out)?;
                        for (item, (_, bytes)) in items.iter().zip(SAMPLES) {
                            item.validate()?;
                            assert_eq!(fs::read(&item.source).map_err(|e| e.to_string())?, bytes);
                        }
                    }
                }
            }
            Ok(())
        })
    })
}

#[test]
#[ignore = "private non-input desktop, fixture-only file writes"]
fn private_provider_files_same_parent() -> AppResult<()> {
    matrix(false)
}

#[test]
#[ignore = "private non-input desktop, fixture-only file writes"]
fn private_provider_files_cross_parent() -> AppResult<()> {
    matrix(true)
}
