use super::*;
use crate::desktop::NativePlacement;
use organizer::{Command, DesktopPlacementMode};
use std::time::{SystemTime, UNIX_EPOCH};

struct LayoutFixture(PathBuf);

impl LayoutFixture {
    fn new() -> Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let dir =
            std::env::temp_dir().join(format!("placement-startup-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }

    fn file(&self) -> PathBuf {
        self.0.join("layout.json")
    }
}

impl Drop for LayoutFixture {
    fn drop(&mut self) {
        let file = self.file();
        let _ = fs::remove_file(file.with_extension("lock"));
        let _ = fs::remove_file(file);
        let _ = fs::remove_dir(&self.0);
    }
}

fn native(align: bool) -> NativePlacement {
    NativePlacement {
        auto_arrange: Some(false),
        align_to_grid: Some(align),
    }
}

#[test]
fn native_placement_is_a_first_layout_default_and_explicit_same_mode_survives_restart() -> Result<()>
{
    let fixture = LayoutFixture::new()?;
    let file = fixture.file();
    let free = DesktopPlacementMode::Free;
    {
        let mut workspace = Workspace::load(&[], Some(file.clone()), native(false))?;
        assert_eq!(workspace.model.snapshot().desktop_placement_mode, free);
        assert_eq!(workspace.model.revision(), 0);
        assert!(!file.exists());

        // Selecting the inherited mode does not change geometry/revision;
        // persisting it still makes that explicit choice survive a restart.
        let commit = workspace
            .model
            .apply(Command::SetDesktopPlacementMode { mode: free })?;
        assert!(commit.change.is_none());
        workspace.save_mode_if_new(&workspace.model)?;
        assert!(file.is_file());
    }
    let reopened = Workspace::load(&[], Some(file), native(true))?;
    assert_eq!(reopened.model.snapshot().desktop_placement_mode, free);
    assert_eq!(reopened.model.revision(), 0);
    Ok(())
}

#[test]
fn native_placement_never_reinterprets_an_existing_layout_or_preview() -> Result<()> {
    let grid = DesktopPlacementMode::Grid;
    let preview = Workspace::load(&[], None, native(false))?;
    assert_eq!(preview.model.snapshot().desktop_placement_mode, grid);

    let fixture = LayoutFixture::new()?;
    let file = fixture.file();
    // Old Grid layouts omitted the property, so keep their Grid behavior.
    let legacy = b" {\n  \"version\": 1,\n  \"layout\": { \"revision\": 7 }\n}\n";
    fs::write(&file, legacy)?;
    let layout = Workspace::load(&[], Some(file.clone()), native(false))?;
    assert_eq!(layout.model.snapshot().desktop_placement_mode, grid);
    assert_eq!(layout.model.revision(), 7);
    layout.save_mode_if_new(&layout.model)?;
    assert_eq!(fs::read(file)?, legacy);
    Ok(())
}
