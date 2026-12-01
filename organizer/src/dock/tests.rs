use super::*;

fn item(name: &str) -> CatalogItem {
    CatalogItem {
        id: ItemId::new(name),
        label: name.into(),
        source: PathBuf::from(format!("source/{name}")),
    }
}

fn form(id: BoxId, form: ContainerForm) -> Command {
    Command::SetContainerForm {
        id,
        form,
        first_box_bounds: None,
    }
}

fn pin(
    id: BoxId,
    items: Vec<ItemId>,
    sources: Vec<ExternalSource>,
    before: Option<TileKey>,
) -> Command {
    Command::PinItems {
        id,
        items,
        sources,
        before,
    }
}

#[test]
fn conversion_and_reordering_share_one_owner_and_preserve_a_mixed_sequence() {
    let (x, y, z) = (item("A.lnk"), item("B.txt"), item("folder"));
    let rows = [x.clone(), y.clone(), z.clone()];
    let mut model = Organizer::from_catalog(rows.clone()).unwrap();
    let owner = BoxId(1);
    let launcher = BoxId(2);
    let bounds = Bounds {
        x: 352,
        y: 48,
        ..Bounds::default()
    };
    model
        .apply(Command::AddBox {
            title: "A".into(),
            bounds: Bounds::default(),
        })
        .unwrap();
    model
        .apply(Command::AddBox {
            title: "B".into(),
            bounds,
        })
        .unwrap();
    model
        .apply(Command::Place {
            item: x.id.clone(),
            home: Home::Box(owner),
        })
        .unwrap();
    model
        .apply(Command::Place {
            item: y.id.clone(),
            home: Home::Box(launcher),
        })
        .unwrap();
    model
        .apply(Command::SetIcon {
            item: x.id.clone(),
            icon: Some("managed.png".into()),
        })
        .unwrap();
    model.apply(form(launcher, ContainerForm::Dock)).unwrap();
    let before = TileKey::Item { item: y.id.clone() };
    model
        .apply(pin(
            launcher,
            vec![x.id.clone()],
            vec![],
            Some(before.clone()),
        ))
        .unwrap();
    model
        .apply(Command::AddSeparator {
            id: launcher,
            before: Some(before.clone()),
        })
        .unwrap();
    model
        .apply(pin(
            launcher,
            vec![z.id.clone()],
            vec![ExternalSource {
                id: z.id.clone(),
                source: z.source.clone(),
                filesystem: true,
            }],
            None,
        ))
        .unwrap();
    let mixed = model.container_view(launcher).unwrap().tiles.clone();
    model
        .apply(Command::SetDockSettings {
            id: launcher,
            settings: DockSettings {
                edge: DockEdge::Left,
                auto_hide: true,
            },
        })
        .unwrap();
    model.apply(form(launcher, ContainerForm::Box)).unwrap();
    let snapshot = model.snapshot();
    assert_eq!(snapshot.boxes[0].members, vec![x.id.clone()]);
    assert_eq!(snapshot.boxes[1].members, vec![y.id.clone()]);
    assert_eq!(snapshot.boxes[1].tiles, mixed);
    assert_eq!(snapshot.boxes[1].bounds, bounds);
    assert!(
        snapshot
            .items
            .iter()
            .find(|row| row.item == z)
            .unwrap()
            .reference_only
    );
    assert_eq!(
        model.icon_override(&x.id).unwrap(),
        std::path::Path::new("managed.png")
    );
    assert_eq!(model.layout().external()[&z.id].source, z.source);
    // Both kinds of references to X keep the exact Shell identity and owner;
    // a normal unpin affects only the target container.
    model
        .apply(Command::UnpinItem {
            id: launcher,
            item: x.id.clone(),
        })
        .unwrap();
    assert_eq!(
        model.container_view(owner).unwrap().members,
        vec![x.id.clone()]
    );
    assert!(!model.container_view(launcher).unwrap().uses_tile(&x.id));
    model.apply(Command::Undo).unwrap();
    assert_eq!(model.container_view(launcher).unwrap().tiles, mixed);
    model.apply(form(launcher, ContainerForm::Dock)).unwrap();
    model
        .apply(Command::UnpinItem {
            id: launcher,
            item: y.id.clone(),
        })
        .unwrap();
    assert!(
        !model
            .container_view(launcher)
            .unwrap()
            .visible_tiles()
            .any(|tile| tile.key() == before)
    );
    assert_eq!(
        model.container_view(launcher).unwrap().members,
        vec![y.id.clone()]
    );
    model.apply(form(launcher, ContainerForm::Box)).unwrap();
    assert_eq!(model.container_view(launcher).unwrap().tiles, mixed);
    let bytes = serde_json::to_vec(model.layout()).unwrap();
    let restarted = Organizer::from_layout(rows, serde_json::from_slice(&bytes).unwrap()).unwrap();
    assert_eq!(model.snapshot(), restarted.snapshot());
}

#[test]
fn legacy_box_members_migrate_and_explicit_pins_survive_a_home_move() {
    let x = item("X.txt");
    let a = BoxId(1);
    let b = BoxId(2);
    let layout = serde_json::from_value(serde_json::json!({
        "next_box": 2, "boxes": {"1":{"id":1,"title":"A","bounds":Bounds::default(),"members":[x.id]},
                               "2":{"id":2,"title":"B","bounds":Bounds::default(),"members":[]}}
    })).unwrap();
    let mut model = Organizer::from_layout([x.clone()], layout).unwrap();
    assert_eq!(
        model.container_view(a).unwrap().tiles[0].item(),
        Some(&x.id)
    );
    model
        .apply(pin(a, vec![x.id.clone()], vec![], None))
        .unwrap();
    model
        .apply(Command::Place {
            item: x.id.clone(),
            home: Home::Box(b),
        })
        .unwrap();
    assert!(model.container_view(a).unwrap().members.is_empty());
    assert_eq!(
        model.container_view(a).unwrap().tiles[0].item(),
        Some(&x.id)
    );
    assert_eq!(model.container_view(b).unwrap().members, vec![x.id.clone()]);
    assert!(
        model
            .apply(Command::UnpinItem {
                id: a,
                item: x.id.clone()
            })
            .unwrap()
            .change
            .is_some()
    );
    assert!(
        model
            .apply(Command::UnpinItem {
                id: a,
                item: x.id.clone()
            })
            .unwrap()
            .change
            .is_none()
    );
    assert_eq!(model.snapshot().items[0].item, x);
}
