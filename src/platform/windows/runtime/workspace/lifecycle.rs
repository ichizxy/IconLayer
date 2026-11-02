use super::*;

pub(super) fn destroy_box(cell: &RefCell<State>) {
    let mut state = cell.borrow_mut();
    if let Some(shell) = &state.shell {
        shell.discard_pending_icons(state.owner);
    }
    state.shell = None;
    state.destroy_surfaces();
}

pub(super) fn run(
    roots: Vec<PathBuf>,
    smoke: bool,
    native_check: bool,
    config_path: Option<PathBuf>,
    real_desktop: bool,
) -> AppResult<()> {
    let _ole = ole::Apartment::new()?;
    let diagnostic_fixture = native_check
        .then(checks::fixture::Fixture::create)
        .transpose()?;
    let roots = diagnostic_fixture
        .as_ref()
        .map_or(roots, |f| vec![f.root.clone()]);
    desktop::find_host().ok_or("未找到 Explorer 桌面宿主")?;
    let path = config_path.unwrap_or_else(|| {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("RustDesktopOrganizer")
            .join("workspace.json")
    });
    let startup = if real_desktop {
        Some(Box::new(crate::platform::windows::startup::Startup::new(
            &std::env::current_exe()?,
            &path,
        ))
            as Box<dyn crate::application::ports::StartupRegistration>)
    } else {
        None
    };
    let backup_directory = path.parent().ok_or("配置路径没有父目录")?.join("backups");
    let images = crate::application::images::ImageLibrary::new(
        crate::infrastructure::images::LocalImages::new(
            path.parent().ok_or("配置路径没有父目录")?.join("images"),
            crate::platform::windows::image_decoder::WicDecoder,
            crate::platform::windows::atomic_file::publish,
        ),
    );
    let repository = JsonConfig::new(path)
        .with_desktop_checkpoint(crate::platform::windows::atomic_file::publish);
    let loaded = repository.load()?;
    if loaded.as_ref().is_some_and(|v| v.recovered_backup) {
        eprintln!("主配置损坏，已使用有效备份");
    }
    let config = loaded.map_or_else(Config::default, |loaded| loaded.config);
    let model = Workspace::new(config, roots)?;
    let manager = Rc::new(RefCell::new(Manager {
        diagnostic_fixture,
        folder_tracker: Default::default(),
        folder_open: BTreeSet::new(),
        blank: None,
        history: Default::default(),
        pending_selection: None,
        deferred_selection: Default::default(),
        desktop_session: DesktopSession::new(if real_desktop {
            Some(Box::new(
                crate::platform::windows::icon_guard::GuardedIcons::start()?,
            ))
        } else {
            None
        }),
        requested_enabled: true,
        requested_shown: true,
        catalog_ready: false,
        include_shell: real_desktop,
        shell_ready: !real_desktop,
        native_layout_ready: !real_desktop,
        native_layout: None,
        shell_catalog_error: None,
        shell_changes: None,
        shell_refresh_pending: false,
        tray: None,
        hotkey: None,
        startup,
        model,
        boxes: BTreeMap::new(),
        icon_cache: IconCachePool::default(),
        controller: null_mut(),
        next_owner: 1,
        port: Port {
            queue: Rc::new(RefCell::new(VecDeque::new())),
            targets: Rc::new(RefCell::new(Vec::new())),
            controller: null_mut(),
            manager: Weak::new(),
            drag_source: Default::default(),
            catalog_ready: None,
            native_regions: Default::default(),
        },
        feed: None,
        deferred_catalog: None,
        saver: None,
        shell: None,
        targets: Vec::new(),
        taskbar_created: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
        recovery_attempt: 0,
        error: None,
        dialog_active: false,
        backup: None,
        backup_directory,
        image_cache: crate::application::image_cache::ImageCache::new(images.repository.clone()),
        images: images.clone(),
        image_target: None,
        themes: crate::application::themes::ThemeExchange::new(
            crate::infrastructure::themes::LocalThemes::new(
                crate::platform::windows::atomic_file::publish,
            )
            .with_images(images.repository.clone()),
        ),
    }));
    manager.borrow_mut().port.manager = Rc::downgrade(&manager);
    let pointer = &*manager as *const RefCell<Manager>;
    // Every native pointer is confined to this message thread. Cleanup runs even
    // when setup fails halfway; workers lose notification targets before HWNDs die.
    unsafe {
        let module = GetModuleHandleW(null());
        let box_class = wide(instance::CLASS);
        let controller_class = wide(CLASS);
        let definition = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: box_class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassExW(&definition) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let definition = WNDCLASSEXW {
            lpfnWndProc: Some(controller_proc),
            lpszClassName: controller_class.as_ptr(),
            ..definition
        };
        if RegisterClassExW(&definition) == 0 {
            UnregisterClassW(box_class.as_ptr(), module);
            return Err(std::io::Error::last_os_error().into());
        }
        let controller = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            controller_class.as_ptr(),
            wide(instance::CONTROLLER).as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            pointer.cast(),
        );
        if controller.is_null() {
            UnregisterClassW(controller_class.as_ptr(), module);
            UnregisterClassW(box_class.as_ptr(), module);
            return Err(std::io::Error::last_os_error().into());
        }
        manager.borrow_mut().controller = controller;
        manager.borrow_mut().port.controller = controller;
        manager.borrow_mut().image_target = Some(UiNotification::new(controller, images::READY));
        let result = (|| -> AppResult<()> {
            let catalog_target = UiNotification::new(controller, CATALOG_READY);
            let catalog_notify = catalog_target.notifier();
            manager.borrow_mut().port.catalog_ready = Some(Rc::new(catalog_target.notifier()));
            manager.borrow_mut().targets.push(catalog_target);
            manager.borrow_mut().tray = Some(Tray::new(controller)?);
            if manager.borrow().model.config().preferences.hotkey_enabled {
                let bindings = manager
                    .borrow()
                    .model
                    .config()
                    .preferences
                    .shortcuts
                    .clone();
                match Hotkey::register(controller, &bindings) {
                    Ok(hotkey) => manager.borrow_mut().hotkey = Some(hotkey),
                    Err(error) => eprintln!("{error}"),
                }
            }
            let target = UiNotification::new(controller, SHELL_READY);
            let shell = ShellWorker::start(shell::WindowsShell::create, target.notifier())?;
            manager.borrow_mut().targets.push(target);
            manager.borrow_mut().shell = Some(Rc::new(shell));
            manager.borrow().refresh_shell();
            if real_desktop {
                manager
                    .borrow()
                    .shell
                    .as_ref()
                    .unwrap()
                    .request_desktop_layout();
            }
            manager.borrow_mut().sync_boxes(false)?;
            let roots = manager.borrow().model.scan_roots().into_iter().collect();
            let feed = CatalogFeed::start_with_catalog(
                roots,
                crate::platform::windows::catalog::WindowsCatalog,
                catalog_notify,
            )?;
            manager.borrow_mut().feed = Some(feed);
            let target = UiNotification::new(controller, SAVE_READY);
            let saver = ConfigSaver::start(repository, target.notifier())?;
            manager.borrow_mut().targets.push(target);
            manager.borrow_mut().saver = Some(saver);
            let target = UiNotification::new(controller, BACKUP_READY);
            let backups = crate::infrastructure::backup::LocalBackups::new(
                manager.borrow().backup_directory.clone(),
                crate::platform::windows::backup_files::publish,
            );
            let worker =
                crate::application::backup_worker::BackupWorker::start(backups, target.notifier())?;
            manager.borrow_mut().targets.push(target);
            manager.borrow_mut().backup = Some(worker);
            manager.borrow_mut().save();
            let _events = recovery::HostEvents::register(controller)?;
            if real_desktop {
                match crate::platform::windows::shell_changes::ShellChanges::register(controller) {
                    Ok(events) => manager.borrow_mut().shell_changes = Some(events),
                    Err(error) => manager.borrow().report(&error.to_string()),
                }
            }
            if real_desktop {
                SetTimer(controller, 5, 1000, None);
            }
            if smoke {
                SetTimer(controller, 1, 3000, None);
            }
            let mut message: MSG = zeroed();
            loop {
                let result = GetMessageW(&mut message, null_mut(), 0, 0);
                if result < 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                if result == 0 {
                    break;
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if native_check {
                checks::run(&manager)?;
            }
            if smoke {
                let manager = manager.borrow();
                if real_desktop && (!manager.shell_ready || !manager.desktop_session.enabled()) {
                    return Err(manager
                        .shell_catalog_error
                        .clone()
                        .unwrap_or_else(|| "真实桌面工作区尚未完成初始化".into())
                        .into());
                }
                let mut boxes = Vec::new();
                for (id, cell) in &manager.boxes {
                    let state = cell.borrow();
                    if IsWindow(state.front) == 0
                        || GetParent(state.front) != state.host
                        || state.tooltip.is_none()
                    {
                        return Err("多盒子原生窗口检查失败".into());
                    }
                    boxes.push(serde_json::json!({"id": id,"name":state.app.title,"items":state.app.items.iter().map(|i| &i.name).collect::<Vec<_>>(),
                        "system_icons":state.app.icons.len(),"namespace_items":state.app.items.iter().filter(|item| item.target.file_path().is_none()).map(|item| &item.name).collect::<Vec<_>>(),"status":state.app.status,"desktop_parent":true}));
                }
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({"mode":"workspace", "boxes":boxes,"icon_cache_bytes":manager.icon_cache.allocated_bytes(),"icon_cache_budget":crate::application::icon_cache::PIXEL_BUDGET,"namespace_ready":manager.shell_ready,"shell_notifications_registered":manager.shell_changes.is_some(),"manages_system_icons":real_desktop,"native_desktop_preserved":!manager.desktop_session.enabled(),"organizer_enabled":manager.desktop_session.enabled(),"boxes_visible":manager.desktop_session.boxes_visible(),"tray_registered":manager.tray.is_some(),"hotkey_registered":manager.hotkey.as_ref().is_some_and(|set|set.count()>0),"hotkey_count":manager.hotkey.as_ref().map_or(0,|set|set.count())})
                    )?
                );
            }
            Ok(())
        })();
        let window_error = manager
            .borrow()
            .boxes
            .values()
            .find_map(|cell| cell.borrow().error.clone());
        if let Some(error) = window_error {
            manager.borrow_mut().error = Some(error);
        }
        manager.borrow_mut().save();
        if let Err(error) = manager.borrow_mut().set_enabled(false) {
            eprintln!("退出时恢复图标失败：{error}");
        }
        manager.borrow_mut().hotkey = None;
        manager.borrow_mut().tray = None;
        manager.borrow_mut().shell_changes = None;
        let blank = manager.borrow_mut().blank.take();
        drop(blank);
        // Invalidate all callbacks, then release workers, then native children.
        manager.borrow_mut().targets.clear();
        manager.borrow_mut().image_target = None;
        manager.borrow_mut().backup = None;
        let feed = manager.borrow_mut().feed.take();
        drop(feed);
        let saver = manager.borrow_mut().saver.take();
        if let Some(saver) = saver {
            if let Err(error) = saver.finish() {
                manager.borrow_mut().error = Some(error.to_string());
            }
        }
        for cell in manager.borrow().boxes.values() {
            destroy_box(cell);
        }
        manager.borrow_mut().boxes.clear();
        manager.borrow_mut().shell = None;
        DestroyWindow(controller);
        UnregisterClassW(controller_class.as_ptr(), module);
        UnregisterClassW(box_class.as_ptr(), module);
        result?;
    }
    let error = manager.borrow_mut().error.take();
    if let Some(error) = error {
        return Err(error.into());
    }
    Ok(())
}
