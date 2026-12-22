//! The preview constructs its own inputs. Never enumerate a desktop folder,
//! resolve shortcuts, or infer which files to use from the current directory.
pub(crate) mod fixed;
mod interactive;
pub(crate) mod portable;
mod receiver;
mod runtime;
pub mod witness;
pub(crate) use interactive::{ShellSamples, shortcut};
pub use receiver::{receipt, receive, verify};
pub(crate) use runtime::{
    app_folder, evidence, evidence_path, local_data, preview_data, project_target, target,
};

use crate::{AppResult, Item, pixels::Image};
use std::{fs, path::PathBuf};

/// A PID may be reused while an earlier preview still has renamed files.
/// Create exclusively; never reuse or clean a directory from a previous run.
pub fn fresh_dir(prefix: &str) -> AppResult<PathBuf> {
    let stamp = std::time::UNIX_EPOCH
        .elapsed()
        .map_err(|e| e.to_string())?
        .as_millis();
    let base = format!("{prefix}-{}-{stamp}", std::process::id());
    let root = target()?;
    for n in 0..100 {
        let path = root.join(if n == 0 {
            base.clone()
        } else {
            format!("{base}-{n}")
        });
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("无法分配独立的预览或检查目录".into())
}

pub const LONG: &str = "年度项目进度与预算汇总报告最终修订版.txt";
pub const PHOTO: usize = 2;
pub const MISSING: usize = 9;
pub const MISSING_NAME: &str = "样本.dat";

pub struct Samples {
    dir: PathBuf,
    root: crate::snapshot::Bound,
    files: Vec<(PathBuf, crate::snapshot::Stamp)>,
}

impl Samples {
    pub fn create() -> AppResult<(Self, Vec<Item>)> {
        let dir = fresh_dir("preview")?;
        let root = crate::snapshot::Bound::directory(&dir)?;
        let _lease = root.lock_directory()?;
        let mut guard = Self {
            dir,
            root,
            files: vec![],
        };
        let mut items = vec![];
        for (id, name) in [
            "资料",
            LONG,
            "海岸.png",
            "会议记录.txt",
            "项目",
            "日程.csv",
            "日落.png",
            "设计稿",
            "Readme.md",
            MISSING_NAME,
            "相册",
            "夏日.png",
        ]
        .into_iter()
        .enumerate()
        {
            let path = guard.dir.join(name);
            if id != MISSING {
                if name.ends_with(".png") {
                    landscape(id).save(&path)?;
                } else if name.contains('.') {
                    fs::write(&path, b"Isolated sample\r\n").map_err(|e| e.to_string())?;
                } else {
                    fs::create_dir(&path).map_err(|e| e.to_string())?;
                }
                if let Some(stamp) = crate::snapshot::stamp(path.as_os_str()) {
                    guard.files.push((path.clone(), stamp));
                }
            }
            items.push(Item {
                name: name.into(),
                source: path.into_os_string(),
            });
        }
        Ok((guard, items))
    }
}
impl Drop for Samples {
    fn drop(&mut self) {
        let Ok(_lease) = self.root.lock_directory() else {
            return;
        };
        for (path, original) in &self.files {
            // Never clean up a replacement file or a user edit from a menu.
            if crate::snapshot::stamp(path.as_os_str()) != Some(*original) {
                continue;
            }
            if path.extension().is_some() {
                let _ = fs::remove_file(path);
            } else {
                let _ = fs::remove_dir(path);
            }
        }
        drop(_lease);
        if self.root.validate().is_ok() {
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

#[test]
fn previews_with_the_same_pid_are_independent() -> AppResult<()> {
    let (first, _) = Samples::create()?;
    let (next, _) = Samples::create()?;
    assert_ne!(first.dir, next.dir);
    if let Ok(build) = project_target() {
        assert_eq!(target()?, build.join("unit"));
        assert_eq!(
            build.parent().unwrap().join(evidence(&first.dir)),
            first.dir
        );
        assert_eq!(
            evidence_path(&build.join("capture/menu.png"))?,
            "target/capture/menu.png"
        );
        assert!(evidence_path(&build.join("../outside")).is_err());
        assert!(evidence(build.parent().unwrap()).is_empty());
    }
    let previous = first.dir.clone();
    drop(first);
    assert!(!previous.exists() && next.dir.join(LONG).is_file());
    Ok(())
}

// A strong silhouette and distinct palettes make stale or generic icons obvious.
pub(crate) fn landscape(id: usize) -> Image {
    let [sky, sun, far, near] = match id {
        PHOTO => [0x78c5ec, 0xfff6bc, 0x317f9f, 0x165671],
        6 => [0xfdaf83, 0xffed9a, 0xce5469, 0x55295e],
        _ => [0x95dece, 0xfff5ce, 0x39ad81, 0x0c6962],
    };
    let mut data = Vec::new();
    for y in 0..192i32 {
        for x in 0..192i32 {
            let color = if y > 158 - x / 3 {
                near
            } else if y > 70 + (x - 42).abs() * 2 / 3 {
                far
            } else if (x - 133).pow(2) + (y - 56).pow(2) < 26 * 26 {
                sun
            } else {
                sky
            };
            data.push(0xff000000 | color);
        }
    }
    Image {
        w: 192,
        h: 192,
        data,
    }
}
