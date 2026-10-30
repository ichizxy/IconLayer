use desktop_organizer::{
    application::{box_session::BoxSession, ports::FileCatalog, workspace::Workspace},
    domain::{
        dock::DockOptions,
        folders::FolderNode,
        layout::{BoxLayout, Monitor, Rect},
        organizer::{Config, GroupKind},
    },
    infrastructure::catalog::FsCatalog,
    ui::box_view::{BoxView, Hit},
};
fn model() -> Workspace {
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop");
    let mut model = Workspace::new(Config::default(), vec![root.clone()]).unwrap();
    model.refresh(vec![FsCatalog.scan(&root)]);
    model
}
fn bytes(w: &Workspace) -> Vec<u8> {
    serde_json::to_vec(w.config()).unwrap()
}
fn monitor(dpi: u32) -> Monitor {
    let r = Rect {
        x: 0,
        y: 0,
        width: 2400,
        height: 1400,
    };
    Monitor {
        name: "fixture".into(),
        bounds: r,
        work: r,
        dpi,
        primary: true,
    }
}
#[test]
fn folders_persist_as_display_links_and_never_enter_file_catalog_items() {
    let mut w = model();
    let initial = w
        .project()
        .into_iter()
        .flat_map(|p| p.items)
        .map(|i| i.target)
        .collect::<Vec<_>>();
    let a = w
        .create_folder(2, "工作".into(), BoxLayout::default())
        .unwrap();
    let b = w
        .create_folder(a, "项目".into(), BoxLayout::default())
        .unwrap();
    assert_eq!(w.config().folder_path(b), vec![2, a, b]);
    assert_eq!(w.config().folder_label(b), "文档 / 工作 / 项目");
    assert_eq!(w.folder_links(a)[0].id, b);
    assert_eq!(
        w.project()
            .into_iter()
            .flat_map(|p| p.items)
            .map(|i| i.target)
            .collect::<Vec<_>>(),
        initial
    );
    let loaded: Config = serde_json::from_slice(&bytes(&w)).unwrap();
    loaded.validate().unwrap();
    assert_eq!(loaded.folders, w.config().folders);
    let old: Config =
        serde_json::from_value(serde_json::to_value(Config::default()).unwrap()).unwrap();
    assert!(old.folders.is_empty());
}
#[test]
fn invalid_cycles_missing_directory_native_and_fallback_links_are_atomic() {
    let mut w = model();
    let a = w
        .create_folder(2, "A".into(), BoxLayout::default())
        .unwrap();
    let b = w
        .create_folder(a, "B".into(), BoxLayout::default())
        .unwrap();
    let before = bytes(&w);
    for parent in [a, b, u64::MAX] {
        assert!(w.reparent_folder(a, Some(parent), None).is_err());
        assert_eq!(bytes(&w), before);
    }
    assert!(
        w.create_folder(2, " ".into(), BoxLayout::default())
            .is_err()
    );
    assert!(
        w.create_folder(2, "bad\0name".into(), BoxLayout::default())
            .is_err()
    );
    assert_eq!(bytes(&w), before);
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let d = w
        .create_group(
            "目录".into(),
            GroupKind::Directory { root },
            BoxLayout::default(),
        )
        .unwrap();
    let before = bytes(&w);
    assert!(
        w.create_folder(d, "不能混入".into(), BoxLayout::default())
            .is_err()
    );
    assert!(w.reparent_folder(a, Some(d), None).is_err());
    assert_eq!(bytes(&w), before);
    let mut c = w.config().clone();
    c.folders.push(FolderNode {
        group: c.fallback,
        parent: 2,
        hidden: false,
    });
    assert!(c.validate().is_err());
    c = w.config().clone();
    c.presentation.entry(2).or_default().desktop = Some(Default::default());
    assert!(c.validate().is_err());
}
#[test]
fn depth_limit_is_checked_before_publishing_and_detach_preserves_subtree() {
    let mut w = model();
    let mut parent = 2;
    let mut first = 0;
    for i in 0..16 {
        parent = w
            .create_folder(parent, format!("层 {i}"), BoxLayout::default())
            .unwrap();
        if i == 0 {
            first = parent;
        }
    }
    let before = bytes(&w);
    assert!(
        w.create_folder(parent, "过深".into(), BoxLayout::default())
            .is_err()
    );
    assert_eq!(bytes(&w), before);
    w.reparent_folder(first, None, None).unwrap();
    assert!(w.config().folder_parent(first).is_none());
    assert_eq!(w.config().folder_path(parent).first(), Some(&first));
    w.config().validate().unwrap();
}
#[test]
fn sibling_order_rename_reparent_and_self_insertion_keep_stable_group_identity() {
    let mut w = model();
    let a = w
        .create_folder(2, "A".into(), BoxLayout::default())
        .unwrap();
    let b = w
        .create_folder(2, "B".into(), BoxLayout::default())
        .unwrap();
    w.reparent_folder(b, Some(2), Some(a)).unwrap();
    assert_eq!(
        w.config().folder_children(2).collect::<Vec<_>>(),
        vec![b, a]
    );
    let before = bytes(&w);
    w.reparent_folder(a, Some(2), Some(a)).unwrap();
    assert_eq!(bytes(&w), before);
    w.rename_group(a, "改名".into()).unwrap();
    w.reparent_folder(a, Some(b), None).unwrap();
    assert_eq!(w.config().folder_label(a), "文档 / B / 改名");
}
#[test]
fn mapping_and_dissolving_promote_contents_and_children_without_changing_targets() {
    let mut w = model();
    let a = w
        .create_folder(2, "A".into(), BoxLayout::default())
        .unwrap();
    let b = w
        .create_folder(a, "B".into(), BoxLayout::default())
        .unwrap();
    let target = w
        .project()
        .into_iter()
        .flat_map(|p| p.items)
        .next()
        .unwrap()
        .target;
    w.map_drop(std::slice::from_ref(&target), a).unwrap();
    assert_eq!(
        w.project()
            .into_iter()
            .find(|p| p.group.id == a)
            .unwrap()
            .items[0]
            .target,
        target
    );
    w.dissolve_group(a, &[]).unwrap();
    assert_eq!(w.config().folder_parent(b), Some(2));
    assert!(
        w.project()
            .into_iter()
            .find(|p| p.group.id == 2)
            .unwrap()
            .items
            .iter()
            .any(|i| i.target == target)
    );
    w.remove_group(2).unwrap();
    assert!(w.config().folder_parent(b).is_none());
    assert!(w.config().groups.iter().any(|g| g.id == b));
}
#[test]
fn backup_restore_and_organization_undo_preserve_tree_and_physical_item_boundaries() {
    let mut w = model();
    let a = w
        .create_folder(2, "A".into(), BoxLayout::default())
        .unwrap();
    let saved = w.backup_snapshot().unwrap();
    w.reparent_folder(a, None, None).unwrap();
    w.restore_organization(saved.clone()).unwrap();
    assert_eq!(w.config().folder_parent(a), Some(2));
    w.remove_group(a).unwrap();
    w.restore_backup(saved, &[monitor(144)]).unwrap();
    assert_eq!(w.config().folder_parent(a), Some(2));
    assert_eq!(w.scan_roots().len(), 1);
    assert!(
        w.project()
            .iter()
            .all(|p| p.items.iter().all(|i| i.target.file_path().is_some()))
    );
}
#[test]
fn folder_only_dock_uses_complete_geometry_hover_scroll_and_typed_hits() {
    let mut w = model();
    let a = w
        .create_folder(2, "A".into(), BoxLayout::default())
        .unwrap();
    let files = w
        .project()
        .into_iter()
        .find(|p| p.group.id == 2)
        .unwrap()
        .items
        .into_iter()
        .map(|i| i.target)
        .collect::<Vec<_>>();
    if !files.is_empty() {
        w.assign_targets(&files, a).unwrap();
    }
    for dpi in [96, 144, 192] {
        let m = monitor(dpi);
        let options = DockOptions {
            zoom: true,
            show_names: true,
            ..Default::default()
        };
        w.configure_dock(2, Some(options.clone()), std::slice::from_ref(&m))
            .unwrap();
        let p = w.project().into_iter().find(|p| p.group.id == 2).unwrap();
        assert!(p.items.is_empty());
        assert_eq!(p.entry_count(), 1);
        assert_eq!(
            p.group.layout.rect,
            options.geometry(1, &p.group.layout, std::slice::from_ref(&m))
        );
        let mut app = BoxSession::preview("probe".into());
        app.layout = p.group.layout.clone();
        app.apply_projection(p);
        let view = BoxView {
            scale: dpi as f32 / 96.,
        };
        let rect = view.item_rect(&app, 0);
        assert_eq!(
            view.hit(&app, rect.x + rect.width / 2, rect.y + rect.height / 2),
            Hit::Folder(a)
        );
        app.dock_hover.focus = 0.;
        app.dock_hover.strength = 1.;
        assert!(view.icon_rect(&app, 0).width > view.icon_size(&app));
        assert_eq!(
            view.hit(
                &app,
                view.item_rect(&app, 0).x + view.item_rect(&app, 0).width / 2,
                view.item_rect(&app, 0).y + view.item_rect(&app, 0).height / 2
            ),
            Hit::Folder(a)
        );
        app.select(0, false);
        assert!(app.selected.is_empty());
        assert!(app.full_name(0).unwrap().contains("虚拟文件夹"));
    }
}
#[test]
fn folder_cannot_be_converted_to_a_dock_without_detaching_first() {
    let mut w = model();
    let a = w
        .create_folder(2, "A".into(), BoxLayout::default())
        .unwrap();
    let before = bytes(&w);
    assert!(
        w.configure_dock(a, Some(Default::default()), &[monitor(96)])
            .is_err()
    );
    assert_eq!(bytes(&w), before);
    w.reparent_folder(a, None, None).unwrap();
    w.configure_dock(a, Some(Default::default()), &[monitor(96)])
        .unwrap();
}
