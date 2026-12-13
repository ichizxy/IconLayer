use organizer::{
    CatalogItem, Command, DesktopPixels, DesktopPlacement, DesktopPlacementMode, ItemId, Organizer,
};
use serde_json::json;

fn smoke() -> Result<(), Box<dyn std::error::Error>> {
    let first = ItemId::new("sample-plan");
    let arrival = ItemId::new("sample-notes");
    let plan = CatalogItem {
        id: first.clone(),
        label: "计划.txt".into(),
        source: "样例桌面/计划.txt".into(),
    };
    let mut model = Organizer::from_catalog([plan.clone()])?;
    let before = model.snapshot();
    let mode = model.apply(Command::SetDesktopPlacementMode {
        mode: DesktopPlacementMode::Free,
    })?;
    let moved = model.apply(Command::PlaceDesktopItems {
        items: vec![DesktopPlacement {
            item: first.clone(),
            pixels: DesktopPixels {
                x: 257,
                y: 183,
                dpi: 144,
            },
        }],
        grid_stack: Default::default(),
    })?;
    model.update_catalog([
        plan,
        CatalogItem {
            id: arrival.clone(),
            label: "备忘.txt".into(),
            source: "样例桌面/备忘.txt".into(),
        },
    ])?;
    model.remember_desktop_arrivals(&[DesktopPlacement {
        item: arrival,
        pixels: DesktopPixels {
            x: 300,
            y: 210,
            dpi: 144,
        },
    }])?;
    let customize = model.apply(Command::SetIcon {
        item: first,
        icon: Some("示例图标/计划.ico".into()),
    })?;
    let arranged = model.snapshot();
    let restore_icon = model.apply(Command::Undo)?;
    let restore_position = model.apply(Command::Undo)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "scenario": "desktop_placement",
            "before": before,
            "arranged": arranged,
            "after_undo": model.snapshot(),
            "changes": [mode, moved, customize, restore_icon, restore_position]
        }))?
    );
    Ok(())
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => {}
        [arg] if arg == "smoke" => {}
        [arg] if arg == "--help" || arg == "-h" => {
            println!("organizer [smoke]  输出纯内存的桌面布局诊断（JSON）");
            return;
        }
        _ => {
            eprintln!("用法：organizer [smoke]");
            std::process::exit(2);
        }
    }
    if let Err(error) = smoke() {
        eprintln!("桌面布局诊断失败：{error}");
        std::process::exit(1);
    }
}
