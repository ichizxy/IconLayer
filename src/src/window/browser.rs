//! Folder contents are a viewport, not additional desktop icons. Only
//! the user's mapping and policy live in the shelf journal and archives.
use super::*;
use crate::{
    model::{
        Frame, Layer, LayoutItem, Rect, Sort,
        board::{PanelFrame, Part},
    },
    render::{Button, DirectoryView, FileCell, Link, Navigation},
    shelf::{Browse, Command as Shelf, Folder, Layout as Shape, TabId},
};
use source::{Feed, Files};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Component, Path, Prefix},
    sync::Arc,
};

mod files;
mod input;
mod source;
mod view;

#[derive(Default)]
pub(super) struct Browser {
    sources: source::Sources,
    pages: HashMap<TabId, Page>,
    focus: Option<TabId>,
    pointer: Option<Point>,
    press: Option<input::Press>,
    pub(super) outgoing: Option<Vec<Bound>>,
}

#[derive(Default)]
struct Page {
    config: Browse,
    entry: Option<Folder>,
    current: Option<Folder>,
    back: Vec<Option<Folder>>,
    forward: Vec<Option<Folder>>,
    feed: Option<Arc<Feed>>,
    data: Option<Arc<Files>>,
    error: Option<&'static str>,
    order: Vec<usize>,
    sort: Option<Sort>,
    sorting: Option<Arc<source::SortJob>>,
    sizes: HashMap<usize, u64>,
    selected: BTreeSet<usize>,
    cursor: Option<usize>,
    created: Option<Bound>,
    reveal: Option<usize>,
    anchor: Option<usize>,
    offset: i64,
    pan: i32,
}

fn local(path: &Path) -> AppResult<()> {
    let mut parts = path.components();
    if !matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        || !matches!(parts.next(), Some(Component::RootDir))
        || parts.any(|v| !matches!(v, Component::Normal(_)))
    {
        return Err("请选择本地文件夹".into());
    }
    Ok(())
}

fn reference(dir: &Bound) -> AppResult<Folder> {
    let path = Path::new(&dir.source);
    local(path)?;
    let stamp = dir
        .version
        .filter(|s| s.is_directory() && s.local())
        .ok_or("无法确认文件夹身份")?;
    Ok(Folder {
        path: path.to_str().ok_or("路径无法保存")?.to_owned(),
        identity: stamp.folder_identity(),
    })
}

fn verify(folder: &Folder) -> AppResult<Bound> {
    let path = Path::new(&folder.path);
    local(path)?;
    for ancestor in path.ancestors().skip(1).filter(|p| p.parent().is_some()) {
        Bound::directory(ancestor)?;
    }
    let root = Bound::directory(path)?;
    if reference(&root)? != *folder {
        return Err("目录已被替换，请重新映射".into());
    }
    Ok(root)
}

impl Page {
    fn new(config: &Browse) -> Self {
        Self {
            config: config.clone(),
            current: config.root.clone(),
            entry: config.root.clone(),
            ..Default::default()
        }
    }

    fn clear_listing(&mut self) {
        self.created = None;
        self.reveal = None;
        self.feed = None;
        self.data = None;
        self.error = None;
        self.order = Vec::new();
        self.sorting = None;
        self.sizes.clear();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
    }

    fn visit(&mut self, dest: Option<Folder>, link: Option<Link>) {
        if self.current == dest {
            return;
        }
        if link == Some(Link::Back) {
            self.forward.push(self.current.take());
        } else {
            self.back.push(self.current.take());
            if self.back.len() > 64 {
                self.back.remove(0);
            }
            if link != Some(Link::Forward) {
                self.forward.clear();
            }
        }
        if self.entry.is_none()
            || (self.back.last() == Some(&None)
                && self.config.root.is_none()
                && link != Some(Link::Forward))
        {
            self.entry = dest.clone();
        }
        self.current = dest;
        self.offset = 0;
        self.pan = 0;
        self.clear_listing();
    }

    fn navigate(&mut self, link: Link) -> AppResult<()> {
        let dest = match link {
            Link::Back => {
                let Some(dest) = self.back.pop() else {
                    return Ok(());
                };
                dest
            }
            Link::Forward => {
                let Some(dest) = self.forward.pop() else {
                    return Ok(());
                };
                dest
            }
            Link::Home => self.config.root.clone(),
            Link::Retry => {
                if let Some(feed) = &self.feed {
                    feed.refresh();
                }
                return Ok(());
            }
            Link::Up | Link::Ancestor(_) => {
                let Some(current) = &self.current else {
                    return Ok(());
                };
                if self.config.confined && self.entry.as_ref() == Some(current) {
                    if self.config.root.is_none() {
                        self.visit(None, None);
                    }
                    return Ok(());
                }
                let n = match link {
                    Link::Ancestor(n) => n,
                    _ => 1,
                };
                let Some(path) = Path::new(&current.path).ancestors().nth(n) else {
                    return Ok(());
                };
                if self.config.confined
                    && self
                        .entry
                        .as_ref()
                        .is_some_and(|entry| !path.starts_with(&entry.path))
                {
                    return Ok(());
                }
                verify(current)?;
                Some(reference(&Bound::directory(path)?)?)
            }
        };
        self.visit(dest, Some(link));
        Ok(())
    }

    fn reorder(&mut self, sort: Option<Sort>) {
        self.sort = sort;
        let Some(files) = &self.data else { return };
        self.sorting = None;
        if self.order.len() != files.order.len() || sort.is_none() {
            self.order.clone_from(&files.order);
        }
        if let Some(sort) = sort {
            if files.rows.len() > 2048
                && let Some(feed) = &self.feed
            {
                self.sorting = feed.sorted(files, &self.sizes, sort);
                if self.sorting.is_some() {
                    return;
                }
            }
            source::SortJob::sort(files, &self.sizes, sort, &mut self.order);
        }
    }

    fn poll(&mut self) -> bool {
        if let Some(order) = self
            .sorting
            .as_ref()
            .and_then(|job| job.done.try_lock().ok()?.take())
        {
            self.order = order;
            self.sorting = None;
            return true;
        }
        let Some(result) = self.feed.as_ref().and_then(|feed| feed.latest()) else {
            return false;
        };
        match result {
            Err(e) => {
                if self.error == Some(e) {
                    return false;
                }
                let feed = self.feed.take();
                self.clear_listing();
                self.feed = feed;
                self.error = Some(e);
            }
            Ok(data) => {
                if self
                    .data
                    .as_ref()
                    .is_some_and(|old| Arc::ptr_eq(old, &data))
                {
                    return false;
                }
                if let Some(old) = self.data.take()
                    && (!self.selected.is_empty()
                        || self.cursor.is_some()
                        || self.anchor.is_some()
                        || !self.sizes.is_empty())
                {
                    let remap = |i: usize| {
                        let row = old.rows.get(i)?;
                        let j = data
                            .rows
                            .binary_search_by(|other| other.source.cmp(&row.source))
                            .ok()?;
                        row.version?.same_file(&data.rows[j].version?).then_some(j)
                    };
                    self.selected = self.selected.iter().copied().filter_map(remap).collect();
                    self.cursor = self.cursor.and_then(remap);
                    self.anchor = self.anchor.and_then(remap);
                    self.sizes = self
                        .sizes
                        .drain()
                        .filter_map(|(i, size)| Some((remap(i)?, size)))
                        .collect();
                }
                if let Some(created) = self.created.take()
                    && let Some(i) = data.rows.iter().position(|row| {
                        row.source == created.source
                            && row
                                .version
                                .zip(created.version)
                                .is_some_and(|(a, b)| a.same_file(&b))
                    })
                {
                    self.selected = BTreeSet::from([i]);
                    self.reveal = Some(i);
                    self.cursor = Some(i);
                    self.anchor = Some(i);
                }
                self.error = None;
                self.order.clear();
                self.data = Some(data);
                self.reorder(self.sort);
            }
        }
        true
    }
}

impl State {
    fn sync_directories(&mut self) {
        let board = &mut self.desktop.board;
        let b = &mut self.browser;
        if b.pages.is_empty() && !board.enabled() {
            return;
        }
        let ws = board.workspace();
        let mut retained = BTreeSet::new();
        let mut visits = BTreeSet::new();
        let mut any = false;
        for panel in &ws.panels {
            for tab in &panel.tabs {
                if tab.browse.root.is_none() && !b.pages.contains_key(&tab.id) {
                    continue;
                }
                retained.insert(tab.id);
                let page = b
                    .pages
                    .entry(tab.id)
                    .or_insert_with(|| Page::new(&tab.browse));
                if page.config.root != tab.browse.root {
                    *page = Page::new(&tab.browse);
                }
                if page.config != tab.browse {
                    if tab.browse.confined && !page.config.confined && page.current.is_some() {
                        page.visit(page.entry.clone(), None);
                        page.back.clear();
                        page.forward.clear();
                        if page.config.root.is_none() {
                            page.back.push(None);
                        }
                    }
                    page.config = tab.browse.clone();
                }
                if page.current.is_some() && tab.browse.root.is_none() {
                    visits.insert(tab.id);
                }
                if panel.active != tab.id || panel.collapsed || self.suspended {
                    if page.feed.is_some() {
                        page.clear_listing();
                    }
                    continue;
                }
                if let Some(dir) = &page.current {
                    any = true;
                    if page.feed.is_none() {
                        page.feed = Some(b.sources.get(dir));
                    }
                    if page.sort != tab.sort {
                        page.reorder(tab.sort);
                    }
                }
            }
        }
        b.pages.retain(|id, _| retained.contains(id));
        if !any {
            b.sources = Default::default();
        }
        if !b.focus.is_some_and(|id| {
            ws.panels.iter().any(|p| p.active == id && !p.collapsed) && b.pages.contains_key(&id)
        }) {
            b.focus = None;
        }
        board.visits(visits);
    }

    fn navigate(&mut self, tab: TabId, link: Link) -> AppResult<()> {
        if let Some(page) = self.browser.pages.get_mut(&tab) {
            page.navigate(link)?;
        }
        self.browser.focus = Some(tab);
        self.sync_directories();
        self.desktop.sync_board();
        Ok(())
    }
}

impl Surface {
    pub(super) fn configure_directory(
        &self,
        ctx: containers::Context,
        cmd: Shelf,
        tab: TabId,
    ) -> HostResult<()> {
        self.check_shelf(ctx)?;
        let mut next = self.state.borrow().desktop.board.workspace().clone();
        let opts = &mut next
            .panels
            .iter_mut()
            .flat_map(|p| &mut p.tabs)
            .find(|t| t.id == tab)
            .ok_or("标签页已关闭")?
            .browse;
        match cmd {
            Shelf::Map(_) => {
                let Some(path) =
                    crate::settings::choose_path(self.dialog_owner(), true).map_err(error)?
                else {
                    return Ok(());
                };
                let path = Path::new(&path);
                local(path)?;
                opts.root = Some(reference(&Bound::directory(path)?)?);
            }
            Shelf::Unmap(_) => opts.root = None,
            Shelf::External(_) => opts.external = !opts.external,
            Shelf::Confine(_) => opts.confined = !opts.confined,
            Shelf::ReadOnly(_) => opts.read_only = !opts.read_only,
            _ => return Err("无效的文件夹命令".into()),
        }
        self.check_shelf(ctx)?;
        let mut state = self.state.borrow_mut();
        let State { desktop, shelf, .. } = &mut *state;
        containers::session(shelf)?.commit(desktop.board.workspace(), &next)?;
        desktop.set_workspace(next);
        if matches!(cmd, Shelf::Map(_) | Shelf::Unmap(_)) {
            state.browser.pages.remove(&tab);
        }
        state.sync_directories();
        drop(state);
        self.redraw();
        self.sync_access();
        Ok(())
    }

    pub(super) fn refresh_directories(&self) {
        if !self.activity.ready() || self.controller.active() {
            return;
        }
        let mut s = self.state.borrow_mut();
        if s.browser.pages.is_empty()
            || s.mouse().held()
            || s.browser.press.is_some()
            || s.settings_open
            || s.desktop.board.capturing()
            || s.desktop.dragging()
            || s.canvas.editing.is_some()
        {
            return;
        }
        let mut changed = false;
        for page in s.browser.pages.values_mut() {
            changed |= page.poll();
        }
        if changed {
            drop(s);
            self.redraw();
        }
    }
}

#[cfg(test)]
mod tests;
