//! Optional read-only Shell checks. Only private desktops may show popups.
//! The current desktop probe requests only its background, never its items.
use super::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
mod installed;
mod refresh;
mod reopen;
mod search_git;

unsafe extern "system" fn owner(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_MENUSELECT {
        refresh::observe(w, l);
        reopen::observe(w, l);
    }
    forward(hwnd, msg, w, l).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, w, l) })
}

#[test]
#[ignore = "live background; capture and cancel only on a private non-input desktop"]
fn current_original_desktop_root() -> AppResult<()> {
    use crate::model::{IconSize, Sort, View};
    crate::fixture::project_target()?;
    crate::check::menus::private(|| {
        with_owner("original-root", |hwnd| {
            let out = crate::fixture::fresh_dir("original-desktop")?;
            let dir = Bound::directory(std::path::Path::new(&shell::desktop_directory(false)?))?;
            let req = Request {
                items: &[],
                mode: Mode::Native,
                owner: hwnd,
                at: POINT { x: 60, y: 50 },
                ..request(&dir)
            };
            for (name, state) in [
                ("original", Some(View::default())),
                ("iconlayer", Some(View::default())),
                (
                    "sorted",
                    Some(View {
                        size: IconSize::Large,
                        grid: false,
                        auto: true,
                        visible: false,
                        sort: Some(Sort::TypeDescending),
                    }),
                ),
                (
                    "reopened",
                    Some(View {
                        size: IconSize::Small,
                        sort: Some(Sort::Name),
                        ..View::default()
                    }),
                ),
                ("keyboard", None),
            ] {
                let mut report = Report::default();
                let native =
                    Native::query_original(&req, false, state, &mut report, &|| dir.validate())?;
                println!(
                    "case={name} source={} fallback={} reason={}",
                    report.source, report.fallback, report.source_reason
                );
                assert!(
                    !report.fallback
                        && matches!(report.source, "desktop_background" | "local_desktop_view")
                );
                assert!(native.layout.is_none() && native.desktop.is_some());
                if let (Some(original::Desktop::Local(view)), Some(state)) =
                    (&native.desktop, state)
                {
                    let folder = view.folder_view()?;
                    let mut mode = FOLDERVIEWMODE::default();
                    let mut size = 0;
                    unsafe { folder.GetViewModeAndIconSize(&mut mode, &mut size) }
                        .map_err(error)?;
                    let flags = unsafe { folder.GetCurrentFolderFlags() }.map_err(error)?;
                    println!("state={state:?} flags={flags:#x} size={size}");
                    assert_eq!(mode, FVM_ICON);
                    assert_eq!(
                        size,
                        match state.size {
                            IconSize::Small => 32,
                            IconSize::Medium => 48,
                            IconSize::Large => 96,
                        }
                    );
                    assert_ne!(flags & FWF_DESKTOP.0 as u32, 0);
                    assert_eq!(flags & FWF_NOICONS.0 as u32 == 0, state.visible);
                    assert_eq!(flags & FWF_AUTOARRANGE.0 as u32 != 0, state.auto);
                    assert_eq!(flags & FWF_SNAPTOGRID.0 as u32 != 0, state.grid);
                    if let Some(sort) = state.sort {
                        use windows::Win32::Storage::EnhancedStorage::{
                            PKEY_ItemNameDisplay, PKEY_ItemTypeText,
                        };
                        let mut columns = [SORTCOLUMN::default()];
                        unsafe { folder.GetSortColumns(&mut columns) }.map_err(error)?;
                        let (key, direction) = match sort {
                            Sort::Name => (PKEY_ItemNameDisplay, SORT_ASCENDING),
                            Sort::TypeDescending => (PKEY_ItemTypeText, SORT_DESCENDING),
                            _ => unreachable!(),
                        };
                        assert_eq!(columns[0].propkey, key);
                        assert_eq!(columns[0].direction, direction);
                    }
                }
                let rows = entries(&native)?;
                for row in rows.iter().filter(|r| !r.separator && name == "original") {
                    println!(
                        "id={} verb={:?} enabled={} caption={}",
                        row.id, row.raw, row.enabled, row.name
                    );
                }
                for verb in ["view", "arrange", "refresh", "paste", "pastelink"] {
                    let mut found = rows.iter().filter(|r| r.raw.as_deref() == Some(verb));
                    let row = found.next().unwrap_or_else(|| panic!("missing {verb}"));
                    assert!(found.next().is_none(), "duplicate {verb}");
                    assert_eq!(!row.child.is_invalid(), matches!(verb, "view" | "arrange"));
                    if verb == "refresh" {
                        // Simulate a menu skin with a detached owner-drawn popup.
                        // Resolve the real desktop offset but never invoke it.
                        let mirror = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
                        unsafe { AppendMenuW(mirror.0, MF_OWNERDRAW, row.id as _, None) }
                            .map_err(error)?;
                        let selection = original::Selection::new(&native, None)?;
                        selection.selected(WPARAM(row.id as _), LPARAM(mirror.0.0 as _));
                        selection.closing(mirror.0);
                        let original::Pick::Shell(picked) = selection.resolve(&native, row.id)?
                        else {
                            panic!("provider command")
                        };
                        assert_eq!(picked.verb.as_deref(), Some("refresh"));
                        picked.verify(&native)?;
                    }
                    if matches!(verb, "view" | "arrange" | "refresh") {
                        assert!(row.enabled);
                    }
                }
                if name == "iconlayer" {
                    let root = native.popup.0;
                    let submenu = desktop_submenu::Submenu::attach(root)?;
                    let index = unsafe { GetMenuItemCount(Some(root)) } as usize - 1;
                    let selected =
                        probe::grouped::drive(hwnd, &[index, 0], &out.join(name), || {
                            native
                                .track_original(
                                    &req,
                                    Some(submenu),
                                    &|| dir.validate(),
                                    &mut report,
                                )
                                .map_err(String::from)
                        })?;
                    assert!(matches!(
                        selected,
                        Some(original::Pick::Host(Choice::Application(Action::Settings)))
                    ));
                    assert_eq!(report.count, 0);
                    println!(
                        "submenu={} commands=0",
                        out.join("iconlayer.2.png").display()
                    );
                }
                if name == "original" {
                    probe::exercise(hwnd, &out, name, probe::Action::Cancel, || {
                        probe::start(hwnd, &native, req.at, HMENU::default(), false, None)?;
                        let selected =
                            native.track_original(&req, None, &|| dir.validate(), &mut report)?;
                        assert!(selected.is_none());
                        probe::finish(hwnd, 0)
                    })?;
                    println!("capture={} commands=0", out.join("original.png").display());
                }
            }
            Ok(())
        })
    })
}

#[test]
#[ignore = "generated folder only; private non-input desktop; cancel every popup"]
fn private_extensions() -> AppResult<()> {
    private("menu-extensions", check)
}

pub(super) fn private(
    name: &'static str,
    test: fn(&mut Request<'_>, &std::path::Path) -> AppResult<()>,
) -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::private(move || {
        let out = crate::fixture::fresh_dir(name)?;
        let path = out.join("Fixture");
        std::fs::create_dir(&path).map_err(|e| e.to_string())?;
        let item = Bound::directory(&path)?;
        let dir = Bound::directory(&out)?;
        with_owner(name, |hwnd| {
            let mut req = Request {
                owner: hwnd,
                layer: false,
                dir: &dir,
                at: POINT { x: 60, y: 50 },
                ..request(&item)
            };
            test(&mut req, &out)
        })?;
        item.validate()?;
        assert!(path.read_dir().map_err(|e| e.to_string())?.next().is_none());
        Ok(())
    })
}

// Never recursively clean the work tree or remove unexpected entries.
struct FixtureRepo(std::path::PathBuf);

impl FixtureRepo {
    // Isolate the work tree without running Git or installing templates.
    fn create(out: &std::path::Path) -> AppResult<Self> {
        let git = out.join(".git");
        std::fs::create_dir(&git).map_err(|e| e.to_string())?;
        let repo = Self(git);
        for name in ["objects", "refs", "refs/heads", "refs/tags"] {
            std::fs::create_dir(repo.0.join(name)).map_err(|e| e.to_string())?;
        }
        std::fs::write(repo.0.join("HEAD"), b"ref: refs/heads/main\n")
            .map_err(|e| e.to_string())?;
        Ok(repo)
    }
}

impl Drop for FixtureRepo {
    fn drop(&mut self) {
        let mut failed = false;
        for result in std::iter::once(std::fs::remove_file(self.0.join("HEAD"))).chain(
            ["refs/tags", "refs/heads", "refs", "objects", ""]
                .map(|name| std::fs::remove_dir(self.0.join(name))),
        ) {
            failed |= result.is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound);
        }
        if failed {
            eprintln!("fixture_repo_cleanup_failed");
            assert!(std::thread::panicking(), "临时仓库清理失败");
        }
    }
}

pub(in crate::menu) fn with_owner(
    name: &str,
    test: impl FnOnce(HWND) -> AppResult<()>,
) -> AppResult<()> {
    assert!(crate::session::isolated());
    let class_name = HSTRING::from(format!("RustIconLayer.{name}"));
    let hwnd = unsafe {
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(None).map_err(error)?.into(),
            lpszClassName: windows::core::PCWSTR(class_name.as_ptr()),
            lpfnWndProc: Some(owner),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(error(windows::core::Error::from_thread()));
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!(""),
            WS_POPUP,
            24,
            24,
            200,
            200,
            None,
            None,
            Some(class.hInstance),
            None,
        )
        .map_err(error)?;
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        let _ = SetFocus(Some(hwnd));
        hwnd
    };
    let result = test(hwnd);
    unsafe { DestroyWindow(hwnd) }.map_err(error)?;
    unsafe {
        UnregisterClassW(
            &class_name,
            Some(GetModuleHandleW(None).map_err(error)?.into()),
        )
    }
    .map_err(error)?;
    result
}

fn styles() -> impl Iterator<Item = (Mode, presenter::Style)> {
    Mode::ALL
        .into_iter()
        .filter_map(|mode| presenter::Style::for_mode(mode).map(|style| (mode, style)))
}

#[test]
#[ignore = "inert provider, owned non-input desktop and keyboard queue"]
fn private_management_shortcuts() -> AppResult<()> {
    private("menu-keys", |fixture, _| {
        let mut req = Request {
            dir: &fixture.items[0],
            items: &[],
            layer: true,
            ..*fixture
        };
        let policy = policy(&req)?;
        for (mode, style) in styles() {
            req.mode = mode;
            let (mut shell, counts) = menu()?;
            shell.layout = Some(Rc::new(layout::Layout::attach(&shell, false, true)?));
            let list = Catalog::new(&req, &shell, &policy)?;
            presenter::management::keyboard(req.owner, req.at, &list, style)?;
            assert_eq!((counts.calls.get(), counts.branch.get()), (0, 0));
        }
        Ok(())
    })
}

#[test]
#[ignore = "read-only desktop background IContextMenu; private non-input desktop; cancel all popups"]
fn private_desktop_background() -> AppResult<()> {
    private("menu-desktop-background", |fixture, out| {
        let mut req = Request {
            dir: &fixture.items[0],
            items: &[],
            layer: true,
            ..*fixture
        };
        let _lock = req.dir.lock_directory()?;
        let preview = shell::view::Preview::default();
        let ops = Operations::new(req.owner, false)?;
        let policy = files::Policy::new(
            &req,
            &ops,
            Arrangement::read(&crate::model::Desktop::default()),
        );
        let session = Session::new(false, false);
        println!("desktop_background_fixture={}", out.display());
        for mode in Mode::ALL {
            req.mode = mode;
            let mut report = Report::default();
            let validate = || req.dir.validate();
            let result = Native::bind(&req, &preview, &validate, &mut report);
            println!(
                "mode={} source={} fallback={} reason={}",
                mode.name(),
                report.source,
                report.fallback,
                report.source_reason
            );
            let shell = result?;
            assert!(matches!(
                report.source,
                "desktop_background" | "folder_background"
            ));
            assert!(shell.preview.is_none());
            shell.layout.as_ref().unwrap().configure(&policy.view)?;
            let drawn = if let Some(style) = presenter::Style::for_mode(mode) {
                let catalog = session.in_menu(|| Catalog::new(&req, &shell, &policy))?;
                presenter::management::observe(
                    req.owner,
                    req.at,
                    &catalog.rows,
                    style,
                    &out.join(format!("{}.png", mode.name())),
                )?;
                Some(catalog)
            } else {
                session.in_menu(|| {
                    probe::exercise(
                        req.owner,
                        out,
                        "native",
                        probe::Action::ObserveManagement,
                        || {
                            assert_eq!(shell.track(&req, Some(&policy), &validate)?, None);
                            Ok(())
                        },
                    )
                })?;
                None
            };
            let root = entries(&shell)?;
            let mut anonymous = 0;
            for e in root.iter().filter(|e| {
                e.offset.is_some() && e.child.is_invalid() && e.raw.is_none() && !e.name.is_empty()
            }) {
                anonymous += 1;
                if let Some(catalog) = &drawn {
                    assert!(
                        catalog
                            .rows
                            .iter()
                            .any(|r| r.label == e.name && !r.enabled && r.command.is_none())
                    );
                } else {
                    assert!(!e.enabled);
                }
            }
            let (visible, disabled) = if let Some(catalog) = &drawn {
                let rows = catalog.rows.iter().filter(|r| !r.label.is_empty());
                (rows.clone().count(), rows.filter(|r| !r.enabled).count())
            } else {
                let rows = root.iter().filter(|e| !e.separator);
                (rows.clone().count(), rows.filter(|e| !e.enabled).count())
            };
            println!(
                "mode={} visible={visible} disabled={disabled} anonymous_disabled={anonymous} management=visible cancelled=true commands=0",
                mode.name()
            );
            validate()?;
        }
        Ok(())
    })
}

#[test]
#[ignore = "current STA desktop background only; no window, tracking, input or invocation"]
fn current_desktop_root() -> AppResult<()> {
    const EVERYTHING: &str = "everything";
    const PASTE_INTO_FILE: &str = "paste into file";
    crate::fixture::project_target()?;
    crate::session::isolate();
    let _sta = shell::Apartment::enter()?;
    let focus = unsafe { GetFocus() };
    let path = crate::fixture::fresh_dir("menu-root")?;
    let dir = Bound::directory(&path)?;
    let _lock = dir.lock_directory()?;
    let preview = shell::view::Preview::default();
    for mode in Mode::ALL {
        let req = Request {
            layer: true,
            items: &[],
            mode,
            ..request(&dir)
        };
        let mut report = Report::default();
        let result = Native::bind(&req, &preview, &|| dir.validate(), &mut report);
        println!(
            "mode={} source={} fallback={} reason={}",
            mode.name(),
            report.source,
            report.fallback,
            report.source_reason
        );
        let shell = result?;
        assert!(
            shell.preview.is_none()
                && matches!(report.source, "desktop_background" | "folder_background")
        );
        let policy = files::Policy::new(
            &req,
            &Operations::new(req.owner, false)?,
            Arrangement::read(&crate::model::Desktop::default()),
        );
        shell.layout.as_ref().unwrap().configure(&policy.view)?;
        // Start from the provider, before projection or file-command redirects
        // can remove a label. Markers select test cases, never command IDs.
        let original = entries(&shell)?;
        let verify = |resolve: &dyn Fn(&Entry) -> AppResult<Choice>| -> AppResult<_> {
            let mut verified = [0; 2];
            for (marker, count) in [EVERYTHING, PASTE_INTO_FILE].into_iter().zip(&mut verified) {
                for entry in original.iter().filter(|e| {
                    e.enabled
                        && e.child.is_invalid()
                        && e.name.to_ascii_lowercase().contains(marker)
                }) {
                    let choice = resolve(entry)?;
                    let Choice::Native { offset, .. } = choice else {
                        return Err(format!("{marker}: 不是原始系统命令"));
                    };
                    assert_eq!(Some(offset), entry.offset);
                    assert!(probe::permit(choice).is_err());
                    let command = req.popup_verb(&shell, req.owner, offset);
                    assert!(std::ptr::eq(command.context, &shell.context));
                    assert_eq!(command.offset, offset);
                    assert!(matches!(
                        command.origin,
                        Origin::Popup { dir: target, items: [], .. } if std::ptr::eq(target, &dir)
                    ));
                    dir.validate()?;
                    files::guard(&shell, offset, &policy)?;
                    assert_eq!(resolve(entry)?, choice);
                    *count += 1;
                }
            }
            Ok(verified)
        };
        let verified;
        let rows: Vec<_> = if crate::menu::presenter::Style::for_mode(mode).is_none() {
            let controls = files::Session::attach(&shell, &policy, true)?;
            let group = manager::Group::attach(&shell, &req, Some(&policy), false)?;
            let mut filter = Filter::new(&req, &shell, group.menu, &controls, &policy);
            filter.init(shell.popup.0)?;
            let root = entries(&shell)?;
            assert!(
                root.last()
                    .is_some_and(|e| e.enabled && e.child == group.menu)
            );
            verified = verify(&|entry| {
                assert!(root.contains(entry));
                assert!(filter.allowed(entry.id));
                shell
                    .selected(entry.id, Some(&controls), Some(group))?
                    .ok_or_else(|| "原生菜单缺少扩展命令".into())
            })?;
            root.into_iter()
                .filter(|e| !e.separator)
                .map(|e| (e.name, e.enabled))
                .collect()
        } else {
            let list = Catalog::new(&req, &shell, &policy)?;
            assert!(
                list.rows
                    .last()
                    .is_some_and(|r| r.enabled && r.forward_accelerators)
            );
            verified = verify(&|entry| {
                let id = list
                    .rows
                    .iter()
                    .find(|r| r.enabled && r.label == entry.name)
                    .and_then(|r| r.command)
                    .ok_or("投影菜单缺少扩展命令")?;
                list.resolve(&shell, id)
            })?;
            list.rows
                .into_iter()
                .filter(|r| !r.label.is_empty())
                .map(|r| (r.label, r.enabled))
                .collect()
        };
        // Compare only the fixed extension markers from the private captures.
        // Never print arbitrary Shell text (it can include file names).
        let state = |marker: &str| {
            rows.iter()
                .find(|(s, _)| s.to_ascii_lowercase().contains(marker))
                .map(|r| r.1)
        };
        println!(
            "visible={} disabled={} management=true everything={:?} paste_into_file={:?} nvidia={:?} everything_verified={} paste_into_file_verified={} popups=0 commands=0",
            rows.len(),
            rows.iter().filter(|r| !r.1).count(),
            state(EVERYTHING),
            state(PASTE_INTO_FILE),
            state("nvidia app"),
            verified[0],
            verified[1],
        );
    }
    assert!(unsafe { GetFocus() } == focus);
    assert!(path.read_dir().map_err(|e| e.to_string())?.next().is_none());
    dir.validate().map_err(String::from)
}

fn check(req: &mut Request<'_>, out: &std::path::Path) -> AppResult<()> {
    let policy = policy(req)?;
    let session = Session::new(false, false);
    let fresh = |req: &Request<'_>| {
        Native::query(
            req,
            shell::context(&[req.items[0].source.clone()], None, req.owner)?,
        )
    };
    let shell = fresh(req)?;
    let entries = entries(&shell)?;
    let descriptions = visibility::identify(
        visibility::scope(req.items),
        &visibility::Path::root(req.items),
        &entries,
    );
    let everything = descriptions
        .iter()
        .flatten()
        .find(|item| item.label.to_lowercase().contains("everything"));
    let archive = descriptions
        .iter()
        .flatten()
        .find(|item| item.label.to_lowercase().contains("7-zip"));
    println!(
        "generated_fixture={} everything={} archive={}",
        out.display(),
        everything.is_some(),
        archive.is_some()
    );
    let mut prefs = session.current();
    prefs.menu_organization = true;
    if let Some(entry) = everything {
        prefs
            .hidden
            .insert((entry.scope, entry.key.trim_start_matches('~').into()));
    }
    // Keep a real, persistent hide/restore witness when Everything is fixed.
    let zip = archive
        .filter(|e| e.persistent())
        .ok_or("缺少可隐藏的 7-Zip")?;
    prefs.hidden.insert((zip.scope, zip.key.clone()));
    let mut nested = None;
    for (mode, style) in styles() {
        req.mode = mode;
        let shell = fresh(req)?;
        let mut list = session.in_menu(|| Catalog::new(req, &shell, &policy))?;
        if everything.is_some() {
            let cmd = list
                .rows
                .iter()
                .find(|r| r.label.to_lowercase().contains("everything"))
                .and_then(|r| r.command)
                .ok_or("Everything 未投影")?;
            let choice = list.resolve(&shell, cmd)?;
            let Choice::Native { offset, .. } = choice else {
                return Err("Everything 未映射为当前系统命令".into());
            };
            files::guard(&shell, offset, &policy)?;
            println!(
                "style={} everything=visible offset={offset} validated=true invoked=0",
                mode.name()
            );
        }
        if archive.is_some() {
            let index = list
                .rows
                .iter()
                .find(|r| r.label.to_lowercase().contains("7-zip"))
                .and_then(|r| r.lazy)
                .ok_or("7-Zip 层级未投影")?;
            let rows = session.in_menu(|| list.load(index, req, &shell, &policy))?;
            let mut verified = 0;
            for id in rows.iter().filter(|r| r.enabled).filter_map(|r| r.command) {
                if let Choice::Native { offset, .. } = list.resolve(&shell, id)? {
                    files::guard(&shell, offset, &policy)?;
                    verified += 1;
                }
            }
            println!(
                "style={} 7-zip_children={} verified={} invoked=0",
                mode.name(),
                rows.len(),
                verified
            );
            if verified == 0 {
                return Err("7-Zip 无可核验命令".into());
            }
            nested = Some(rows.len());
            let png = out.join(format!("{}-archive.png", mode.name()));
            assert_eq!(
                presenter::exercise(req.owner, req.at, &rows, style, &|| true, None, &png)?,
                None
            );
        }
        let png = out.join(format!("{}-all.png", mode.name()));
        assert_eq!(
            presenter::exercise(req.owner, req.at, &list.rows, style, &|| true, None, &png)?,
            None
        );
    }
    session.commit(prefs)?;
    for (mode, style) in styles() {
        req.mode = mode;
        let shell = fresh(req)?;
        let list = session.in_menu(|| Catalog::new(req, &shell, &policy))?;
        assert_eq!(
            list.rows
                .iter()
                .any(|r| r.label.to_lowercase().contains("everything")),
            everything.is_some_and(|e| !e.persistent())
        );
        assert!(
            !list
                .rows
                .iter()
                .any(|r| r.label.to_ascii_lowercase().contains("7-zip"))
        );
        assert!(list.rows.last().unwrap().label.starts_with("桌面管理"));
        let png = out.join(format!("{}-filtered.png", mode.name()));
        assert_eq!(
            presenter::exercise(req.owner, req.at, &list.rows, style, &|| true, None, &png)?,
            None
        );
    }
    req.mode = Mode::Native;
    for (complete, name) in [(false, "native-filtered"), (true, "native-complete")] {
        let shell = fresh(req)?;
        session.in_menu(|| {
            probe::exercise(req.owner, out, name, probe::Action::Cancel, || {
                assert_eq!(
                    shell.track_inner(req, Some(&policy), &|| Ok(()), complete)?,
                    None
                );
                Ok(())
            })
        })?;
        let present = super::entries(&shell)?
            .iter()
            .any(|r| r.name.to_lowercase().contains("everything"));
        assert_eq!(
            present,
            everything.is_some_and(|e| complete || !e.persistent())
        );
        assert_eq!(
            super::entries(&shell)?
                .iter()
                .any(|r| r.name.to_ascii_lowercase().contains("7-zip")),
            complete
        );
        println!("case={name} everything={present} visible_archive_children={nested:?} invoked=0");
    }
    Ok(())
}
