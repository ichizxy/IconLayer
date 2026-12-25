//! A save point belongs to the running IconLayer session. No Explorer writes,
//! startup policy changes, or menu and command imports.
mod daily;
mod metadata;
mod store;
#[cfg(test)]
mod tests;

use super::*;
use crate::{
    model::codec as layout,
    settings::{ArchiveInfo, Archives, Preferences as Appearance},
    shelf::codec as shelf,
};
pub(super) use daily::Daily;
use std::path::PathBuf;
use store::Snapshot;

struct Staged<'a> {
    desktop: Desktop,
    next: Appearance,
    artwork: crate::icon::CheckedIcons<'a>,
}

pub(super) struct Host<'a> {
    surface: &'a Surface,
    revision: u64,
    root: AppResult<PathBuf>,
}

impl<'a> Host<'a> {
    pub(super) fn daily(surface: &'a Surface, revision: u64) -> Option<Self> {
        let enabled = {
            let state = surface.state.borrow();
            state.source().layer && state.shelf.is_some()
        };
        (enabled && crate::session::personal()).then(|| Self {
            surface,
            revision,
            root: crate::fixture::local_data(),
        })
    }

    #[cfg(test)]
    pub(super) fn fixture(surface: &'a Surface, root: &std::path::Path) -> Self {
        assert!(crate::session::isolated());
        assert_eq!(
            root.parent(),
            Some(crate::fixture::target().unwrap().as_path())
        );
        Self {
            surface,
            revision: surface.state.borrow().revision,
            root: Ok(root.to_owned()),
        }
    }

    // Inside the editor OLE is deliberately disabled. Check the host lease
    // and monitor layout without borrowing State across the Windows calls.
    fn check(&self) -> AppResult<()> {
        let app = self.surface;
        let (lease, expected) = {
            let s = app.state.borrow();
            (s.session()?, s.source().layer.then(|| s.layout.clone()))
        };
        if let Some(expected) = expected {
            lease.ok_or("桌面会话已结束")?.check()?;
            if Layout::physical()? != expected {
                return Err("屏幕布局已改变，请重新打开设置".into());
            }
        }
        let s = app.state.borrow();
        if app.activity.closed() || s.suspended || s.revision != self.revision || s.mouse().held() {
            return Err("桌面已改变，请重新打开设置".into());
        }
        s.shelf
            .as_ref()
            .ok_or("当前桌面未启用收纳")?
            .as_ref()
            .map_err(Clone::clone)?;
        Ok(())
    }

    fn capture(&self) -> AppResult<Snapshot> {
        let layout = self.surface.state.borrow().layout.clone();
        let bounds = layout.display_bounds();
        self.capture_on(&layout, &bounds)
    }

    fn capture_on(&self, layout: &Layout, bounds: &[crate::model::Rect]) -> AppResult<Snapshot> {
        self.check()?;
        let state = self.surface.state.borrow();
        let record = state.desktop.archive_layout()?;
        let (display, loose) = metadata::capture(&state.desktop, &record, layout, bounds)?;
        let workspace = state.desktop.board.workspace();
        let styles = Appearance {
            size: state.desktop.icon_size(),
            grid_spacing: state.desktop.grid_spacing(),
            icons: self.surface.settings.current().icons,
            ..Appearance::default()
        };
        let (artwork, custom) = state.images.archive_icons()?;
        Ok(Snapshot {
            icons: record.count(),
            panels: workspace.panels.len(),
            custom,
            layout: layout::encode(&record, 1)?,
            artwork,
            shelf: shelf::encode(workspace)?,
            styles: desktop_settings::codec::encode(&styles)?.into_bytes(),
            display,
            loose,
            sizes: metadata::sizes(&state.desktop, &record),
        })
    }

    fn stage<'b>(&self, data: &'b Snapshot) -> AppResult<Staged<'b>> {
        let record = layout::decode_archive(&data.layout)?;
        let workspace = shelf::decode(&data.shelf)?;
        let style = desktop_settings::codec::decode(
            std::str::from_utf8(&data.styles).map_err(|_| "图标样式损坏")?,
        )?;
        let animate = crate::animation::motion_enabled();
        let current = self.surface.settings.current();
        let s = self.surface.state.borrow();
        let artwork = s.images.validate_icon_archive(&data.artwork)?;
        if data.icons != record.count()
            || data.panels != workspace.panels.len()
            || data.custom != artwork.count()
        {
            return Err("存档内容与摘要不符".into());
        }
        let next = Appearance {
            icons: style.icons,
            size: style.size,
            grid_spacing: style.grid_spacing,
            ..current
        };
        let mut desktop = restore(&s.desktop, &s.layout, &record, &next, workspace, animate)?;
        metadata::restore_sizes(data, &record, &s.desktop, &mut desktop);
        Ok(Staged {
            desktop,
            next,
            artwork,
        })
    }

    fn publish(&self, staged: Staged<'_>, recovery: store::Recovery) -> AppResult<()> {
        let Staged {
            desktop,
            next,
            artwork,
        } = staged;
        let app = self.surface;
        let mut s = app.state.borrow_mut();
        let State {
            shelf,
            images,
            desktop: live,
            ..
        } = &mut *s;
        let session = shelf
            .as_mut()
            .ok_or("当前桌面未启用收纳")?
            .as_mut()
            .map_err(|e| e.clone())?;
        // Each store checks its own base before replacing it. Undo successful
        // writes only; artwork (including its caches) is the last fallible step.
        if let Err((error, incomplete)) =
            session.commit_archive(live.board.workspace(), desktop.board.workspace(), || {
                app.settings
                    .commit_archive(&next, || images.restore_icons(artwork))
            })
        {
            if incomplete {
                return Err(format!("{error}；未能完全回退，请使用加载前备份"));
            }
            recovery.discard();
            return Err(error);
        }
        session.reset_history();
        session.reset_arrivals();
        *live = desktop;
        s.browser = Default::default();
        s.canvas.directories.clear();
        s.set_appearance(&next);
        s.invalidate_profile();
        drop(s);
        recovery.commit();
        app.files.clear_history();
        app.invalidate_operation();
        app.redraw();
        app.sync_access();
        Ok(())
    }
}

fn restore(
    live: &Desktop,
    layout: &Layout,
    record: &LayoutRecord,
    style: &Appearance,
    workspace: crate::shelf::Workspace,
    animate: bool,
) -> AppResult<Desktop> {
    let mut desktop = live.clone();
    // The old board must not prune the restored focus. A projected board
    // must avoid the restored loose icons, not their pre-load positions.
    desktop.board = Default::default();
    desktop.board.set_design(live.board.design());
    desktop.restore_archive_with_spacing(record, style.size, style.grid_spacing)?;
    desktop.align_grid()?;
    desktop.install_board(workspace, &layout.monitors, animate);
    Ok(desktop)
}

impl Archives for Host<'_> {
    fn list(&self) -> AppResult<Vec<ArchiveInfo>> {
        store::list(self.root.as_ref().map_err(Clone::clone)?)
    }

    fn open_folder(&self) -> AppResult<()> {
        store::open_folder(self.root.as_ref().map_err(Clone::clone)?, |folder| {
            crate::shell::activate(self.surface.dialog_owner(), folder, || self.check())?;
            Ok(())
        })
    }

    fn save(&self) -> AppResult<()> {
        store::save(self.root.as_ref().map_err(Clone::clone)?, &self.capture()?)
    }

    fn delete(&self, id: &str) -> AppResult<()> {
        self.check()?;
        store::delete(self.root.as_ref().map_err(Clone::clone)?, id)
    }

    fn load(&self, id: &str) -> AppResult<()> {
        let root = self.root.as_ref().map_err(Clone::clone)?;
        let data = store::load(root, id)?;
        let staged = self.stage(&data)?;
        // An archive is data, not permission to start watching another
        // directory or to lift the current page's restrictions.
        let extra = {
            let state = self.surface.state.borrow();
            let current = state.desktop.board.workspace();
            staged
                .desktop
                .board
                .workspace()
                .panels
                .iter()
                .flat_map(|p| &p.tabs)
                .filter_map(|t| {
                    let f = t.browse.root.as_ref()?;
                    let known = current.panels.iter().flat_map(|p| &p.tabs).any(|old| {
                        old.browse.root.as_ref() == Some(f)
                            && (!old.browse.read_only || t.browse.read_only)
                            && (!old.browse.confined || t.browse.confined)
                    });
                    (!known).then_some(f.path.as_str())
                })
                .collect::<std::collections::BTreeSet<_>>()
        };
        if !extra.is_empty() {
            if crate::session::isolated() {
                return Err("隔离检查不能授权新的文件夹映射".into());
            }
            let mut message = String::from("存档将新增文件夹映射或放宽访问限制。是否继续？");
            for path in extra.iter().take(8) {
                message.push('\n');
                message.push_str(path);
            }
            if extra.len() > 8 {
                message.push_str(&format!("\n… 共 {} 个目录", extra.len()));
            }
            if unsafe {
                MessageBoxW(
                    Some(self.surface.dialog_owner()),
                    &HSTRING::from(message),
                    w!("恢复文件夹映射"),
                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                )
            } != IDYES
            {
                return Err("已取消加载存档".into());
            }
            self.check()?;
        }
        let recovery = store::prepare(root, &self.capture()?)?;
        self.publish(staged, recovery)
    }
}
