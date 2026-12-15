//! Mutating commands shared by the keyboard and the menu. A command owns
//! one immutable selection, not permission to act on later path occupants.
mod checks;
mod clipboard;
mod erase;
mod history;
mod paste;
mod receipt;
mod transfer;

use crate::{
    AppResult,
    menu::create,
    snapshot::{self, Bound},
};
pub use checks::check;
pub(crate) use clipboard::{acknowledge_recycle, cut_ids};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::{Component, Path, Prefix},
    rc::Rc,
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
    // Failed moves with a verified copy are still disk mutations.
    pub copied_only: usize,
    pub uncertain: usize,
    pub skipped: usize,
    pub unattempted: usize,
    // A provider cancelled an attempted item without a side effect.
    // The batch can also be cancelled before dispatch or after a mutation.
    pub interrupted: usize,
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
    Skipped,
    Unattempted,
}

impl Outcome {
    pub(crate) fn changed(&self) -> bool {
        self.completed + self.uncertain + self.copied_only > 0
    }

    pub(crate) fn needs_report(&self) -> bool {
        self.failed + self.uncertain + self.skipped > 0 || (self.cancelled && self.completed > 0)
    }

    // Start with an untouched batch. A stopped loop need not reconstruct
    // the suffix, which is distinct from the subset safe to retry.
    fn batch(count: usize) -> Self {
        Self {
            unattempted: count,
            ..Self::default()
        }
    }

    fn cancelled(count: usize) -> Self {
        Self {
            cancelled: true,
            ..Self::batch(count)
        }
    }

    fn done(n: usize) -> Self {
        Self {
            completed: n,
            ..Self::default()
        }
    }
    fn add(&mut self, result: ResultItem) {
        match result {
            ResultItem::Unattempted => return,
            ResultItem::Skipped => self.skipped += 1,
            ResultItem::Complete => self.completed += 1,
            ResultItem::Renamed => {
                self.completed += 1;
                self.renamed += 1;
            }
            ResultItem::Cancelled => {
                self.cancelled = true;
                self.interrupted += 1;
            }
            ResultItem::Aborted => {
                // Cancel can arrive after some descendants were created.
                self.cancelled = true;
                self.uncertain += 1;
            }
            ResultItem::Failed => self.failed += 1,
            ResultItem::Uncertain => self.uncertain += 1,
        }
        self.unattempted -= 1;
    }
}

type Validate<'a> = &'a dyn Fn() -> AppResult<()>;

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

pub struct Operations {
    hwnd: HWND,
    live: bool,
    busy: Cell<bool>,
    clip: clipboard::Clipboard,
    paste_report: RefCell<Option<paste::Report>>,
    history: RefCell<Option<Rc<history::Batch>>>,
    invalidated: Cell<bool>,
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
            paste_report: RefCell::new(None),
            history: RefCell::new(None),
            invalidated: Cell::new(false),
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
        self.invalidated.set(false);
        Ok(Running(&self.busy))
    }

    pub fn clear_history(&self) {
        self.invalidated.set(true);
        self.history.take();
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
        self.paste_report.take();
        if !self.can_execute(cmd, items, dir) {
            return Err("当前选择或位置不可操作".into());
        }
        let gate = || self.validate_operation(check);
        gate()?;
        match cmd {
            Copy | Cut => self.publish(items, cmd == Cut, &gate),
            Paste | PasteLink => self.paste(dir, cmd == PasteLink, &gate),
            Recycle | Permanent => self.erase(items, cmd == Permanent, &gate),
            Rename => self.rename(&items[0], rename.ok_or("未指定名称")?, &gate),
            Undo | Redo => self.replay(cmd, &gate),
        }
    }

    fn validate_operation(&self, check: Validate<'_>) -> AppResult<()> {
        check()?;
        if self.invalidated.get() {
            return Err("操作已失效".into());
        }
        Ok(())
    }

    fn rename(&self, item: &Bound, name: &str, check: Validate<'_>) -> AppResult<Outcome> {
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
        let mut batch = history::Batch::default();
        batch.add(history::Step::relocate(
            Command::Rename,
            after,
            parent,
            path,
        ));
        self.remember(batch);
        Ok(Outcome::done(1))
    }
}

fn same(a: &Bound, b: &Bound) -> bool {
    a.version
        .zip(b.version)
        .is_some_and(|(a, b)| a.same_file(&b))
}
