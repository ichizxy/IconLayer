use organizer::{BoxId, CatalogItem, Command, Home, ItemId, Organizer};
use serde_json::json;

fn smoke() -> Result<(), Box<dyn std::error::Error>> {
    let id = ItemId::new("sample-plan");
    let mut model = Organizer::from_catalog([
        CatalogItem {
            id: id.clone(),
            label: "计划.txt".into(),
            source: "样例桌面/计划.txt".into(),
        },
        CatalogItem {
            id: ItemId::new("sample-notes"),
            label: "备忘.txt".into(),
            source: "样例桌面/备忘.txt".into(),
        },
    ])?;
    let before = model.snapshot();
    let box_id = BoxId(1);
    let mut changes = Vec::new();
    for command in [
        Command::CreateBox {
            id: box_id,
            title: "待办".into(),
        },
        Command::Place {
            item: id.clone(),
            home: Home::Box(box_id),
        },
        Command::SetPinned {
            item: id.clone(),
            pinned: true,
        },
        Command::SetIcon {
            item: id.clone(),
            icon: Some("应用资源/计划.ico".into()),
        },
    ] {
        changes.push(model.apply(command)?);
    }
    let organized = model.snapshot();
    changes.push(model.apply(Command::SetIcon {
        item: id.clone(),
        icon: None,
    })?);
    let after_icon_restore = model.snapshot();
    changes.push(model.apply(Command::Place {
        item: id.clone(),
        home: Home::Desktop,
    })?);
    changes.push(model.apply(Command::SetPinned {
        item: id,
        pinned: false,
    })?);
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "scenario": "organize_without_file_operations",
            "before": before,
            "organized": organized,
            "after_icon_restore": after_icon_restore,
            "after_release": model.snapshot(),
            "changes": changes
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
            println!("cargo run [-- smoke]  输出新版模型的收纳、固定和图标恢复快照");
            println!("cargo run --example self_draw_desktop  打开夹具预览");
            return;
        }
        _ => {
            eprintln!("不支持此参数。运行 cargo run -- --help 查看新版入口。");
            std::process::exit(2);
        }
    }
    if let Err(error) = smoke() {
        eprintln!("模型诊断失败：{error}");
        std::process::exit(1);
    }
}
