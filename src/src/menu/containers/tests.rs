use super::{Command::*, rows::Menu, *};
use crate::{menu::presenter::Row, shelf::Placement};

fn placement() -> Placement {
    Placement {
        screen: "test".into(),
        x: 0,
        y: 0,
        width: 360,
        height: 260,
    }
}

fn commands(menu: &Menu) -> Vec<Command> {
    fn visit(menu: &Menu, rows: &[Row], result: &mut Vec<Command>) {
        for row in rows {
            if let Some(i) = row.command {
                let value = menu.resolve(i);
                assert_eq!(value.is_ok(), row.enabled());
                result.extend(value);
            }
            visit(menu, &row.children, result);
        }
    }
    let mut result = Vec::new();
    visit(menu, &menu.rows, &mut result);
    assert!(menu.resolve(usize::MAX).is_err());
    result
}

#[test]
fn edit_locked_convert_and_restore_empty() -> AppResult<()> {
    let mut ws = Workspace::default();
    let history = History {
        undo: true,
        redo: false,
    };
    let manage = Menu::build(&ws, Scope::Manage, history)?;
    assert_eq!(
        commands(&manage),
        [Create(Layout::Grid), Create(Layout::Dock), Undo]
    );
    let id = ws.create(Layout::Grid, "方案", placement())?;
    let old = ws.panel(id).unwrap().active;
    let panel = |ws: &Workspace| Menu::build(ws, Scope::Panel(id), history);
    let available = commands(&panel(&ws)?);
    assert!(!available.contains(&RemoveTab(old)) && !available.contains(&Detach(old)));
    for vertical in [false, true] {
        assert!(available.contains(&Dock { id, vertical }));
    }
    assert!(available.contains(&Collapse(id, true)));
    let active = ws.add_tab(id, "排期")?;
    assert!(commands(&panel(&ws)?).contains(&Detach(active)));
    let p = ws.panel_mut(id).unwrap();
    p.locked = true;
    p.collapsed = true;
    p.style.transparency = 100;
    p.style.header = crate::shelf::Header::None;
    assert_eq!(
        commands(&panel(&ws)?),
        [
            Edit(id),
            NewTab(id),
            Activate(old),
            RemoveTab(active),
            Map(active),
            External(active),
            Confine(active),
            ReadOnly(active),
            Convert(id, Layout::List),
            Convert(id, Layout::Columns),
            Convert(id, Layout::Details),
            SortPage(active, Some(icon_kernel::command::Sort::Name)),
            SortPage(active, Some(icon_kernel::command::Sort::Type)),
            SortPage(active, Some(icon_kernel::command::Sort::Size)),
            SortPage(active, Some(icon_kernel::command::Sort::Modified)),
            SortPage(active, Some(icon_kernel::command::Sort::Extension)),
            Organize(active),
            Lock(id, false),
            Collapse(id, false),
            Dissolve(id),
            Undo,
        ]
    );
    let mut manage = Menu::build(&ws, Scope::Manage, history)?;
    assert!(commands(&manage).contains(&Activate(active)));
    manage.rows[0].enabled = false;
    assert!(
        manage
            .resolve(manage.rows[0].children[0].command.unwrap())
            .is_err()
    );
    ws.dissolve(id)?;
    assert!(panel(&ws).is_err());
    let collect = Menu::build(
        &ws,
        Scope::Collect {
            allow_release: false,
        },
        history,
    )?;
    assert_eq!(
        commands(&collect),
        [Create(Layout::Grid), Create(Layout::Dock)]
    );
    Ok(())
}

#[test]
fn pages_bound_maximum_capacity_and_keep_distinct_targets() -> AppResult<()> {
    use std::collections::HashSet;
    let mut ws = Workspace::default();
    let name = "A&B 收纳盒".repeat(8);
    let id = ws.create(Layout::List, &name, placement())?;
    while ws.add_tab(id, &name).is_ok() {}
    let panel = ws.panel(id).unwrap();
    assert_eq!(panel.tabs.len(), 1024);
    let collect = Scope::Collect {
        allow_release: true,
    };
    let menu = Menu::build(&ws, collect, History::default())?;
    let expected = panel
        .tabs
        .iter()
        .map(|t| Collect(t.id))
        .chain([Release])
        .collect::<Vec<_>>();
    assert_eq!(commands(&menu), expected);
    let targets: Vec<_> = menu.rows.iter().flat_map(|row| &row.children).collect();
    assert_eq!(
        targets
            .iter()
            .map(|r| &r.label)
            .collect::<HashSet<_>>()
            .len(),
        1024
    );
    assert!(targets[1023].label.starts_with("1024 · A&&B"));
    assert!(targets[1023].label.ends_with('…'));
    assert!(
        !commands(&Menu::build(&ws, Scope::Panel(id), History::default())?).contains(&NewTab(id))
    );

    let mut ws = Workspace::default();
    let id = ws.create(Layout::Dock, "移回桌面", placement())?;
    let first = ws.panel(id).unwrap().active;
    ws.panel_mut(id).unwrap().tabs[0].name.push_str("\n\t");
    let menu = Menu::build(&ws, collect, History::default())?;
    assert_eq!(menu.rows[0].label, "1 · 移回桌面");
    let second = ws.add_tab(id, "常用")?;
    for _ in 1..128 {
        ws.create(Layout::Dock, "常用", placement())?;
    }
    ws.raise(id)?;
    let menu = Menu::build(&ws, collect, History::default())?;
    let values = commands(&menu);
    assert_eq!(&values[..2], &[Collect(first), Collect(second)]);
    assert_eq!(values.len(), 130);
    assert!(
        !commands(&Menu::build(&ws, Scope::Panel(id), History::default())?)
            .contains(&Detach(second))
    );
    Ok(())
}

mod private;

#[test]
fn details_columns_can_each_toggle_but_not_remove_the_last_field() -> AppResult<()> {
    use crate::model::Sort;
    let mut ws = Workspace::default();
    let id = ws.create(Layout::Details, "详细", placement())?;
    let actions = |ws: &Workspace| {
        Menu::build(ws, Scope::Panel(id), History::default()).map(|m| commands(&m))
    };
    let all = actions(&ws)?;
    for (col, _) in crate::shelf::DETAIL_FIELDS {
        assert!(all.contains(&ToggleColumn(id, col)));
        if col != Sort::Size {
            let style = &mut ws.panel_mut(id).unwrap().style;
            style.columns = style.columns.toggled(col).unwrap();
        }
    }
    assert!(!actions(&ws)?.contains(&ToggleColumn(id, Sort::Size)));
    Ok(())
}
