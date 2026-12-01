//! Read-only bridge from the same disposable fixture catalogue the prototype
//! displays. This diagnostic does not change the window or live input model.
use crate::{Result, fixture::Fixture, host::Ids};
use organizer::{BoxId, CatalogItem, Command, Home, Organizer};
use serde_json::{Value, json};
use std::path::Path;

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

fn project(fixture: &Fixture) -> Result<Value> {
    let mut render_ids = Ids::default();
    let mut bindings = Vec::new();
    let mut catalog = Vec::new();
    for path in fixture.item_paths()? {
        let id = fixture.file_identity(&path)?;
        let label = path
            .file_name()
            .ok_or("夹具项目缺少名称")?
            .to_string_lossy()
            .into_owned();
        bindings.push(json!({ "render_id": render_ids.id(&path), "item_id": id }));
        catalog.push(CatalogItem {
            id,
            label,
            source: path,
        });
    }
    let item = catalog
        .iter()
        .find(|item| has_extension(&item.source, "txt"))
        .ok_or("整理投影需要文本样例；请生成新的标准夹具")?
        .id
        .clone();
    let icon = catalog
        .iter()
        .find(|item| has_extension(&item.source, "ico"))
        .ok_or("整理投影需要图标样例；请生成新的标准夹具")?
        .source
        .clone();
    let mut model = Organizer::from_catalog(catalog)?;
    let box_id = BoxId(1);
    let mut changes = Vec::new();
    for command in [
        Command::CreateBox {
            id: box_id,
            title: "待办".into(),
        },
        Command::Place {
            item: item.clone(),
            home: Home::Box(box_id),
        },
        Command::SetPinned {
            item: item.clone(),
            pinned: true,
        },
        Command::SetIcon {
            item: item.clone(),
            icon: Some(icon),
        },
    ] {
        changes.push(model.apply(command)?);
    }
    let organized = model.snapshot();
    changes.push(model.apply(Command::SetIcon {
        item: item.clone(),
        icon: None,
    })?);
    let after_icon_restore = model.snapshot();
    changes.push(model.apply(Command::Place {
        item: item.clone(),
        home: Home::Desktop,
    })?);
    changes.push(model.apply(Command::SetPinned {
        item,
        pinned: false,
    })?);
    Ok(json!({
        "scope": "disposable_fixture_projection",
        "fixture": fixture.root,
        "render_bindings": bindings,
        "organized": organized,
        "after_icon_restore": after_icon_restore,
        "after_release": model.snapshot(),
        "changes": changes,
    }))
}

pub(crate) fn run(fixture: Fixture) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&project(&fixture)?)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, time::SystemTime};

    struct TempFixture {
        root: PathBuf,
    }
    impl Drop for TempFixture {
        fn drop(&mut self) {
            for name in ["01 Plan.txt", "03 Renamed.txt", "02 Artwork.ico"] {
                let _ = fs::remove_file(self.root.join(name));
            }
            let _ = fs::remove_dir(&self.root);
        }
    }

    #[test]
    fn fixture_projection_keeps_file_identity_as_render_order_changes() -> Result<()> {
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "organizer-projection-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&root)?;
        let _cleanup = TempFixture { root: root.clone() };
        let text = root.join("01 Plan.txt");
        let artwork = root.join("02 Artwork.ico");
        fs::write(&text, b"contents stay in place")?;
        fs::write(&artwork, b"projection does not decode artwork")?;
        let fixture = Fixture { root };
        let first = project(&fixture)?;
        assert_eq!(fs::read(&text)?, b"contents stay in place");
        assert_eq!(fs::read(&artwork)?, b"projection does not decode artwork");
        let identity = first["organized"]["dock"][0].clone();
        assert_eq!(first["render_bindings"][0]["item_id"], identity);
        assert_eq!(first["render_bindings"][0]["render_id"], 0);
        assert_eq!(first["organized"]["revision"], 4);
        assert_eq!(first["after_release"]["dock"], json!([]));

        let renamed = fixture.root.join("03 Renamed.txt");
        fs::rename(&text, &renamed)?; // Test action only, not part of the model.
        let second = project(&fixture)?;
        assert_eq!(second["organized"]["dock"][0], identity);
        assert_eq!(second["render_bindings"][1]["item_id"], identity);
        assert_eq!(second["render_bindings"][1]["render_id"], 1);
        assert_eq!(fs::read(&renamed)?, b"contents stay in place");
        let projected = second["organized"]["items"]
            .as_array()
            .ok_or("projection item vector missing")?
            .iter()
            .find(|item| item["id"] == identity)
            .ok_or("renamed fixture item missing")?;
        assert_eq!(projected["source"], json!(renamed));
        assert_eq!(projected["home"], json!({"kind":"box", "box_id":1}));
        Ok(())
    }
}
