//! A save point belongs to the running IconLayer session. No Explorer writes,
//! startup policy changes, or menu and command imports.
mod store;

use super::*;
use crate::{
    model::codec as layout,
    settings::{ArchiveInfo, Archives, Preferences as Appearance},
    shelf::codec as shelf,
};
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
            state.source.layer && state.shelf.is_some()
        };
        (enabled && crate::storage::personal()).then(|| Self {
            surface,
            revision,
            root: crate::fixture::local_data(),
        })
    }

    #[cfg(test)]
    pub(super) fn fixture(surface: &'a Surface, root: &std::path::Path) -> Self {
        assert!(crate::check::isolated());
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
            (s.session()?, s.source.layer.then(|| s.layout.clone()))
        };
        if let Some(expected) = expected {
            lease.ok_or("桌面会话已结束")?.check()?;
            if Layout::physical()? != expected {
                return Err("屏幕布局已改变，请重新打开设置".into());
            }
        }
        let s = app.state.borrow();
        if app.activity.closed() || s.suspended || s.revision != self.revision || s.press.is_some()
        {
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
        self.check()?;
        let state = self.surface.state.borrow();
        let record = state.desktop.archive_layout()?;
        let workspace = state.desktop.board.workspace();
        let styles = Appearance {
            size: state.desktop.icon_size(),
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
            ..current
        };
        let mut desktop = s.desktop.clone();
        desktop.install_board(workspace, &s.layout.monitors, animate);
        desktop.restore_archive(&record, next.size)?;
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
        if let Err(error) = session.replace_archive(desktop.board.workspace()) {
            recovery.discard();
            return Err(error);
        }
        if let Err((error, incomplete)) = app
            .settings
            .commit_archive(&next, || images.restore_icons(artwork))
        {
            if session.replace_archive(live.board.workspace()).is_err() || incomplete {
                return Err(format!("{error}；未能完全回退，请使用自动备份"));
            }
            recovery.discard();
            return Err(error);
        }
        session.reset_history();
        *live = desktop;
        s.set_appearance(&next);
        drop(s);
        recovery.commit();
        app.files.clear_history();
        app.invalidate_operation();
        app.redraw();
        app.sync_access();
        Ok(())
    }
}

impl Archives for Host<'_> {
    fn list(&self) -> AppResult<Vec<ArchiveInfo>> {
        store::list(self.root.as_ref().map_err(Clone::clone)?)
    }

    fn save(&self) -> AppResult<()> {
        store::save(
            self.root.as_ref().map_err(Clone::clone)?,
            &self.capture()?,
            false,
        )
    }

    fn load(&self, id: &str) -> AppResult<()> {
        let root = self.root.as_ref().map_err(Clone::clone)?;
        let data = store::load(root, id)?;
        let staged = self.stage(&data)?;
        let recovery = store::prepare(root, &self.capture()?)?;
        self.publish(staged, recovery)
    }
}
