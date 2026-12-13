//! Mutating commands shared by the keyboard and the menu. A command owns
//! one immutable selection, not permission to act on later path occupants.
mod checks;
mod clipboard;
mod erase;
mod receipt;
mod transfer;

use crate::{
    AppResult,
    menu::create,
    snapshot::{self, Bound},
};
pub use checks::check;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::{Component, Path, Prefix},
};
use windows::Win32::Foundation::HWND;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Copy,
    Cut,
    Paste,
    PasteLink,
    Recycle,
    Permanent,
    Rename,
    Undo,
    Redo,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub completed: usize,
    pub renamed: usize,
    pub failed: usize,
    pub uncertain: usize,
    pub cancelled: bool,
}

// Errors before a commit are retryable by the user. Once a side effect
// might have happened, never replay it or guess a compensating operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResultItem {
    Complete,
    Renamed,
    Aborted,
    Cancelled,
    Failed,
    Uncertain,
}

impl Outcome {
    fn done(n: usize) -> Self {
        Self {
            completed: n,
            ..Self::default()
        }
    }
    fn add(&mut self, result: ResultItem) {
        match result {
            ResultItem::Complete => self.completed += 1,
            ResultItem::Renamed => {
                self.completed += 1;
                self.renamed += 1;
            }
            ResultItem::Cancelled => self.cancelled = true,
            ResultItem::Aborted => {
                // Cancel can arrive after some descendants were created.
                self.cancelled = true;
                self.uncertain += 1;
            }
            ResultItem::Failed => self.failed += 1,
            ResultItem::Uncertain => self.uncertain += 1,
        }
    }
}

type Validate<'a> = &'a dyn Fn() -> AppResult<()>;

#[derive(Clone, PartialEq)]
struct Rename {
    item: Bound,
    // Exact version, including for a directory (Bound.valid intentionally
    // ignores changes to its contents when used as a destination).
    previous: String,
    redo: bool,
}

fn local_path(path: &Path) -> bool {
    let mut parts = path.components();
    matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && matches!(parts.next(), Some(Component::RootDir))
        && parts.all(|part| match part {
            Component::Normal(name) => name.to_str().is_some_and(|s| {
                !s.ends_with([' ', '.']) && !s.contains(':') && !s.chars().any(char::is_control)
            }),
            _ => false,
        })
}

// Existence checks must inspect the name, not a link target. A dangling
// symlink occupies its name and is never a safe destination.
fn vacant(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

fn local(b: &Bound) -> bool {
    local_path(Path::new(&b.source)) && b.version.is_some_and(|v| v.local()) && b.valid()
}

fn unique(items: &[Bound]) -> bool {
    let mut names = HashSet::new();
    !items.is_empty()
        && items.iter().all(|item| {
            Path::new(&item.source).file_name().is_some()
                && local(item)
                && names.insert(&item.source)
        })
}

impl Rename {
    fn valid(&self) -> bool {
        local(&self.item)
            && snapshot::stamp(&self.item.source) == self.item.version
            && vacant(&Path::new(&self.item.source).with_file_name(&self.previous))
    }
}

pub struct Operations {
    hwnd: HWND,
    live: bool,
    busy: Cell<bool>,
    clip: clipboard::Clipboard,
    history: RefCell<Option<Rename>>,
    substitute: RefCell<Option<erase::Substitute>>,
}

struct Running<'a>(&'a Cell<bool>);
impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl Operations {
    pub fn new(hwnd: HWND, live: bool) -> AppResult<Self> {
        if live && crate::check::isolated() {
            return Err("隔离窗口不能接入系统文件操作".into());
        }
        Ok(Self {
            hwnd,
            live,
            busy: Cell::new(false),
            clip: Default::default(),
            history: RefCell::new(None),
            substitute: RefCell::new(None),
        })
    }

    pub(crate) fn live(&self) -> bool {
        self.live
    }

    pub fn available(&self, cmd: Command, items: &[Bound], dir: &Bound) -> bool {
        let Ok(_guard) = self.enter() else {
            return false;
        };
        self.can_execute(cmd, items, dir)
    }

    fn can_execute(&self, cmd: Command, items: &[Bound], dir: &Bound) -> bool {
        use Command::*;
        match cmd {
            Copy | Cut => unique(items),
            Rename => items.len() == 1 && unique(items),
            Paste | PasteLink => {
                dir.version.is_some_and(|v| v.is_directory()) && local(dir) && self.can_paste()
            }
            Permanent | Recycle => {
                (self.live || self.substitute.borrow().is_some()) && unique(items)
            }
            Undo | Redo => self.history_for(cmd).is_some(),
        }
    }

    fn enter(&self) -> AppResult<Running<'_>> {
        if self.busy.replace(true) {
            return Err("操作正在进行中".into());
        }
        Ok(Running(&self.busy))
    }

    pub fn clear_history(&self) {
        self.history.take();
    }

    fn forget(&self, observed: &Rename) {
        let mut current = self.history.borrow_mut();
        if current.as_ref() == Some(observed) {
            current.take();
        }
    }

    fn history_for(&self, cmd: Command) -> Option<Rename> {
        let h = self.history.borrow().clone()?;
        if !h.valid() {
            self.forget(&h);
            return None;
        }
        (self.history.borrow().as_ref() == Some(&h) && h.redo == (cmd == Command::Redo))
            .then_some(h)
    }

    pub fn observe_history(&self, snapshot: &[crate::snapshot::Entry]) {
        let Some(h) = self.history.borrow().clone() else {
            return;
        };
        // A missing row is evidence even if the file is already back by
        // the time this notification runs. Never revive an invalid token.
        let previous = Path::new(&h.item.source).with_file_name(&h.previous);
        if !snapshot
            .iter()
            .any(|e| e.item.source == h.item.source && e.version == h.item.version)
            || snapshot
                .iter()
                .any(|e| Path::new(&e.item.source) == previous)
            || !h.valid()
        {
            self.forget(&h);
        }
    }

    pub fn execute(
        &self,
        cmd: Command,
        items: &[Bound],
        dir: &Bound,
        rename: Option<&str>,
        check: Validate<'_>,
    ) -> AppResult<Outcome> {
        use Command::*;
        let _running = self.enter()?;
        if !self.can_execute(cmd, items, dir) {
            return Err("当前选择或位置不可操作".into());
        }
        check()?;
        let result = match cmd {
            Copy | Cut => self.publish(items, cmd == Cut, check),
            Paste | PasteLink => self.paste(dir, cmd == PasteLink, check),
            Recycle | Permanent => self.erase(items, cmd == Permanent, check),
            Rename => self.rename(&items[0], rename.ok_or("未指定名称")?, false, check),
            Undo | Redo => {
                let h = self.history_for(cmd).ok_or("没有可恢复的改名")?;
                self.rename(&h.item, &h.previous, !h.redo, &|| {
                    check()?;
                    if self.history_for(cmd).as_ref() != Some(&h) {
                        return Err("改名记录已失效".into());
                    }
                    Ok(())
                })
            }
        };
        if matches!(cmd, Paste | PasteLink | Recycle | Permanent)
            && result
                .as_ref()
                .is_ok_and(|out| out.completed + out.uncertain > 0)
        {
            self.clear_history()
        }
        result
    }

    fn rename(
        &self,
        item: &Bound,
        name: &str,
        redo: bool,
        check: Validate<'_>,
    ) -> AppResult<Outcome> {
        let parent = item.parent_directory()?;
        let _ancestors = transfer::guard_directory(&parent)?;
        let path = Path::new(&item.source);
        let previous = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("无法保留原文件名")?;
        if previous == name {
            return Ok(Outcome::default());
        }
        check()?;
        if snapshot::stamp(&item.source) != item.version {
            return Err("项目已改变".into());
        }
        create::rename(&parent, item, name)?;
        self.history.take();
        let next = path.with_file_name(name);
        let Ok(after) = parent.child(&next) else {
            return Ok(Outcome {
                uncertain: 1,
                ..Default::default()
            });
        };
        if !same(item, &after) {
            return Ok(Outcome {
                uncertain: 1,
                ..Default::default()
            });
        }
        self.history.replace(Some(Rename {
            item: after,
            previous: previous.into(),
            redo,
        }));
        Ok(Outcome::done(1))
    }
}

fn same(a: &Bound, b: &Bound) -> bool {
    a.version
        .zip(b.version)
        .is_some_and(|(a, b)| a.same_file(&b))
}
