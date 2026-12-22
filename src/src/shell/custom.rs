//! Custom pixels use the same generation, preview queue, LRU and overlay
//! pipeline as Shell artwork. No file reads or resizing in the paint path.
use super::*;
use crate::icon::{Change, CheckedIcons, Cleanup, Confirmed, Pending, SIDE};

pub(super) fn load(
    key: Key,
    item: &Bound,
    full: Option<bool>,
    art: Artwork,
    previews: bool,
) -> Reply {
    let entry = decode(item, key, |name| {
        let Ok(mut image) = art.scaled(key.1) else {
            return if full.is_some() {
                recycle::icon(key, full)
            } else {
                super::load(name, key, previews)
            };
        };
        let mut badge = overlay::Patch::default();
        if full.is_none()
            && !crate::session::isolated()
            && let Ok(factory) = unsafe {
                SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(
                    &HSTRING::from(name.as_os_str()),
                    None,
                )
            }
        {
            badge = overlay::apply(&factory, &mut image);
        }
        Loaded {
            key,
            image: Some(image),
            badge,
            kind: Kind::Icon,
        }
    });
    if full.is_some() {
        Reply::BinIcon(entry, full)
    } else {
        Reply::Image(entry)
    }
}

impl Images {
    /// Exercise the real request and cache paths without handing generated
    /// objects to any third-party image provider or overlay handler.
    #[cfg(test)]
    pub(crate) fn settle_fixture(&mut self, id: usize, px: i32) -> AppResult<()> {
        if !crate::session::isolated() || self.tx.is_some() || self.worker.is_some() {
            return Err("仅可用于隔离静态图标缓存".into());
        }
        let (tx, jobs) = mpsc::sync_channel(1);
        let (send, rx) = mpsc::channel();
        self.tx = Some(tx);
        self.rx = rx;
        self.request((id, px));
        self.tx.take();
        if let Ok((epoch, request)) = jobs.try_recv() {
            let reply = match request {
                Request::Image(key, _) => Reply::Image(Loaded {
                    key,
                    image: Some(stock_icon(SIID_FOLDER)?),
                    badge: Default::default(),
                    kind: Kind::Icon,
                }),
                Request::Custom(key, item, None, art) => load(key, &item, None, art, false),
                _ => return Err("意外的隔离请求".into()),
            };
            send.send((epoch, reply)).map_err(|_| "隔离请求失败")?;
            if !self.poll() {
                return Err("隔离缓存没有更新".into());
            }
        }
        if self.kind(id, px) != Some(Kind::Icon) {
            return Err("缺少图标".into());
        }
        Ok(())
    }

    pub(crate) fn use_custom_icons(&mut self, root: AppResult<std::path::PathBuf>) {
        let mut store = root.and_then(Store::open);
        if let Ok(store) = &mut store {
            store.bind(&self.sources);
        }
        self.custom = Some(store);
    }

    fn occupancy(&self, id: usize) -> AppResult<Option<bool>> {
        if !recycle::is_bin(&self.sources[id]) {
            return Ok(None);
        }
        self.bin
            .as_ref()
            .filter(|watch| watch.row == Some(id))
            .and_then(|watch| watch.occupied)
            .map(Some)
            .ok_or_else(|| "暂时无法确认回收站状态，请刷新后重试".into())
    }

    fn icon_store(&self) -> AppResult<&Store> {
        self.custom
            .as_ref()
            .ok_or("仅支持日常桌面")?
            .as_ref()
            .map_err(Clone::clone)
    }

    pub(crate) fn archive_icons(&self) -> AppResult<(Vec<u8>, usize)> {
        self.icon_store()?.archive()
    }

    pub(crate) fn validate_icon_archive<'a>(&self, bytes: &'a [u8]) -> AppResult<CheckedIcons<'a>> {
        self.icon_store()?.validate_archive(bytes)
    }

    pub(crate) fn restore_icons(&mut self, checked: CheckedIcons<'_>) -> AppResult<()> {
        let affected = self
            .custom
            .as_mut()
            .ok_or("仅支持日常桌面")?
            .as_mut()
            .map_err(|e| e.clone())?
            .restore_archive(checked, &self.sources)?;
        self.invalidate_icons(affected);
        Ok(())
    }

    pub(crate) fn preview_icon(&self, id: usize) -> AppResult<(Option<bool>, Option<Image>)> {
        let store = self.icon_store()?;
        let full = self.occupancy(id)?;
        let art = store.artwork(id, &self.sources[id], full);
        Ok((full, art.map(|a| a.scaled(SIDE)).transpose()?))
    }

    pub(crate) fn icon_cleanup(&self) -> Option<Cleanup> {
        self.custom.as_ref()?.as_ref().ok()?.unbound(&self.sources)
    }

    pub(crate) fn prepare_icon(
        &self,
        id: usize,
        full: Option<bool>,
        change: Change,
    ) -> AppResult<Pending> {
        if self.occupancy(id)? != full {
            return Err("回收站状态已改变，请重新选择".into());
        }
        self.icon_store()?.prepare(id, &self.sources, full, change)
    }

    #[cfg(test)]
    pub(crate) fn edit_icon(
        &mut self,
        id: usize,
        full: Option<bool>,
        change: Change,
    ) -> AppResult<()> {
        self.apply_icon(id, full, self.prepare_icon(id, full, change)?, None)
            .map_err(Into::into)
    }

    pub(crate) fn apply_icon(
        &mut self,
        id: usize,
        full: Option<bool>,
        pending: Pending,
        cleanup: Option<Confirmed>,
    ) -> crate::failure::HostResult<()> {
        if self.occupancy(id)? != full {
            return Err("回收站状态已改变，请重新选择".into());
        }
        let store = self
            .custom
            .as_mut()
            .ok_or("仅支持日常桌面")?
            .as_mut()
            .map_err(|e| e.clone())?;
        let affected = store.apply(id, &self.sources, pending, cleanup)?;
        self.invalidate_icons(affected);
        Ok(())
    }

    fn invalidate_icons(&mut self, affected: std::collections::HashSet<usize>) {
        if affected.is_empty() {
            return;
        }

        // Reject every older reply, including an in-flight thumbnail at a
        // different zoom level. Leave unrelated ready images untouched.
        self.cancel_requests(Invalidation::Artwork);
        self.ready.retain(|&(row, _), entry| {
            if !affected.contains(&row) {
                return true;
            }
            self.bytes -= entry.value.bytes();
            false
        });
        if let Some(watch) = &mut self.bin {
            watch.rebind(&self.sources);
            self.rescan_bin(false);
        }
    }
}
