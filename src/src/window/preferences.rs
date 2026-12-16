//! Only preview modes have a persistent layout. Explorer owns the desktop.
//! Every acceptance window is stateless unless it owns a fresh fixture.
use super::*;
use crate::model::{IconSize, LayoutAction, LayoutItem, LayoutRecord, LayoutStore, ObjectKey};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub(super) struct Preferences {
    store: LayoutStore,
    saved: Option<(u64, u64, Option<usize>)>,
    _locks: Vec<fs::File>,
}
type Start = (Preferences, Option<LayoutRecord>);

fn layout_fixture(root: &Path) -> bool {
    crate::check::isolated()
        && crate::fixture::target().is_ok_and(|target| root.parent() == Some(target.as_path()))
        && root
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("layout-"))
}

fn temporary(reason: &str) {
    // Never include user paths or arbitrary Shell messages in diagnostics.
    let reason = match reason {
        "布局记录正在使用" => "writer_busy",
        "布局来自更新版本，已停止写入" => "newer_version",
        _ => "storage_unavailable",
    };
    eprintln!(
        r#"{{"layout_session":"temporary","reason":"{reason}","message":"本次预览的布局不会保存"}}"#
    );
}

impl Preferences {
    fn open(root: &Path, scope: &str) -> AppResult<Start> {
        let mut path = root.to_owned();
        let mut locks = vec![Bound::directory(root)?.lock_directory()?];
        for part in [crate::fixture::app_folder(root, "data")?, "layouts", scope] {
            path.push(part);
            match fs::create_dir(&path) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => {
                    return Err("无法创建布局目录".into());
                }
                _ => {}
            }
            locks.push(Bound::directory(&path)?.lock_directory()?);
        }
        let (store, record) = LayoutStore::open(&path)?;
        Ok((
            Self {
                store,
                saved: None,
                _locks: locks,
            },
            record,
        ))
    }
}

fn preview_scope(mode: menu::Source) -> Option<&'static str> {
    match mode {
        menu::Source::Preview => Some("preview"),
        menu::Source::Shell => Some("shell-preview"),
        menu::Source::Layer => None,
    }
}

#[test]
fn desktop_does_not_resolve_preview_storage_or_bypass_isolation() {
    crate::check::isolate();
    assert_eq!(preview_scope(menu::Source::Preview), Some("preview"));
    assert_eq!(preview_scope(menu::Source::Shell), Some("shell-preview"));
    let (mode, _) = menu::parse(&["--takeover".into()]).unwrap();
    assert_eq!(preview_scope(mode), None);
    assert!(
        Window::start(Vec::new(), mode, menu::Mode::Native, || panic!(
            "opened preview storage"
        ))
        .is_err()
    );
    assert!(Window::interactive(Vec::new(), mode, menu::Mode::Native).is_err());
}

impl Window {
    pub(super) fn interactive(
        items: Vec<Item>,
        mode: menu::Source,
        theme: menu::Mode,
    ) -> AppResult<Self> {
        if crate::check::isolated() {
            return Err("隔离会话不能访问个人布局".into());
        }
        Self::start(items, mode, theme, crate::fixture::preview_data)
    }

    fn start(
        items: Vec<Item>,
        mode: menu::Source,
        theme: menu::Mode,
        root: impl FnOnce() -> AppResult<PathBuf>,
    ) -> AppResult<Self> {
        // Never open, restore or overwrite a previous desktop layout, even
        // when a preview has a valid store or a writer is still running.
        let Some(name) = preview_scope(mode) else {
            let source = Source::new(&items, true)?;
            return Self::create(
                items,
                source,
                Some(Startup {
                    layout: None,
                    theme,
                }),
                false,
            );
        };
        let source = Source::new(&items, false)?;
        let start = match root().and_then(|path| Preferences::open(&path, name)) {
            Ok(start) => Some(start),
            Err(error) => {
                temporary(&error);
                None
            }
        };
        Self::create(
            items,
            source,
            Some(Startup {
                layout: start,
                theme,
            }),
            true,
        )
    }

    /// Exercise the interactive selector and both stores without creating an HWND.
    pub(crate) fn portable_layout(target: &Path, items: Vec<Item>) -> AppResult<()> {
        use crate::model::{Rect, Screen, View};
        let source = Source::new(&items, false)?;
        let list = Listing {
            stamps: items.iter().map(|i| snapshot::stamp(&i.source)).collect(),
            parsing: items.iter().map(|i| i.source.clone()).collect(),
            items,
        };
        let screen = Screen {
            id: "portable".into(),
            work: Rect {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 800,
            },
            dpi: 96,
            physical_dpi: 96,
            line_px: 20,
            checkboxes: true,
            labels: list
                .items
                .iter()
                .map(|item| vec![item.name.clone()])
                .collect(),
        };
        for (mode, size) in [
            (menu::Source::Preview, IconSize::Large),
            (menu::Source::Shell, IconSize::Small),
        ] {
            let name = preview_scope(mode).ok_or("缺少预览布局域")?;
            let root = crate::fixture::preview_data()?;
            if !crate::check::isolated() || root != target {
                return Err("预览布局未使用独立测试目录".into());
            }
            let mut desktop = Desktop::listed(
                list.rows(&source, true, true),
                View {
                    size,
                    ..View::default()
                },
            );
            desktop.reflow(vec![screen.clone()])?;
            let expected = desktop.record();
            let (mut prefs, prior) = Preferences::open(&root, name)?;
            if prior.is_some() {
                return Err("测试目录中已有布局".into());
            }
            prefs.store.save(&expected)?;
            drop(prefs);
            let (prefs, record) = Preferences::open(&root, name)?;
            if prefs.store.generation() != 1 || record != Some(expected) {
                return Err("预览布局重开不一致".into());
            }
        }
        Ok(())
    }

    pub(crate) fn check_preview(
        items: Vec<Item>,
        mode: menu::Source,
        root: &Path,
    ) -> AppResult<Self> {
        if !layout_fixture(root) || mode == menu::Source::Layer {
            return Err("预览测试只能使用独立夹具".into());
        }
        Self::start(items, mode, menu::Mode::Native, || Ok(root.to_owned()))
    }

    pub(crate) fn check_layout(
        items: Vec<Item>,
        root: &Path,
        unresolved: Option<usize>,
    ) -> AppResult<Self> {
        if !layout_fixture(root)
            || items
                .iter()
                .any(|i| Path::new(&i.source).parent() != Some(root.join("items").as_path()))
        {
            return Err("布局测试只能使用独立夹具".into());
        }
        let source = Source::layout_fixture(&items, unresolved)?;
        Self::create(
            items,
            source,
            Some(Startup {
                layout: Some(Preferences::open(root, "preview")?),
                theme: menu::Mode::Native,
            }),
            false,
        )
    }
}

impl Listing {
    pub(super) fn rows(&self, source: &Source, samples: bool, first: bool) -> Vec<LayoutItem> {
        self.items
            .iter()
            .enumerate()
            .map(|(id, item)| {
                let mut row = source
                    .bind(item, self.stamps[id])
                    .layout_item(&item.name, &self.parsing[id]);
                // Generated samples have different paths and file IDs each launch.
                // New preview files created after launch have no persistent slot.
                if samples {
                    row.unresolved_leaf = None;
                    row.key = first.then(|| {
                        let mut identity = b"sample:".to_vec();
                        identity.extend((id as u64).to_le_bytes());
                        ObjectKey {
                            identity,
                            leaf: vec![],
                        }
                    });
                }
                row
            })
            .collect()
    }
}

impl Surface {
    pub(crate) fn save_layout(&self) -> AppResult<u64> {
        let mut session = self.preferences.borrow_mut();
        let Some(prefs) = session.as_mut() else {
            return Ok(0);
        };
        let (state, record) = {
            let s = self.state.borrow();
            let state = (s.generation, s.desktop.revision(), s.desktop.focus());
            if prefs.saved == Some(state) || s.press.is_some() || self.controller.active() {
                return Ok(prefs.store.generation());
            }
            (state, s.desktop.record())
        };
        if let Err(error) = prefs.store.save(&record) {
            if !self.state.borrow().samples {
                return Err(error);
            }
            // A write can be denied after a successful open. Drop the
            // writer once: no timer retries or later overwrite on exit.
            *session = None;
            temporary(&error);
            return Ok(0);
        }
        prefs.saved = Some(state);
        Ok(prefs.store.generation())
    }

    pub(super) fn arrange(&self, action: LayoutAction) -> AppResult<()> {
        let changed = self.apply_arrangement(action)?;
        if changed {
            self.files.clear_history();
            self.save_layout()?;
        }
        Ok(())
    }

    pub(super) fn zoom(&self, delta: i32) {
        if self.state.borrow().press.is_some() {
            return;
        }
        let total = self.wheel.get() + delta;
        let steps = total / WHEEL_DELTA as i32;
        self.wheel.set(total % WHEEL_DELTA as i32);
        if steps == 0 {
            return;
        }
        use IconSize::*;
        let sizes = [Small, Medium, Large];
        let current = self.state.borrow().desktop.view().size;
        let index = sizes.iter().position(|&s| s == current).unwrap() as i32;
        let size = sizes[(index + steps).clamp(0, sizes.len() as i32 - 1) as usize];
        if size != current {
            self.perform_action(crate::command::Action::Layout(LayoutAction::Size(size)));
        }
    }
}
