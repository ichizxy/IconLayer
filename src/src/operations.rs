//! Mutating commands shared by the keyboard and the menu. A command owns
//! one immutable selection, not permission to act on later path occupants.
mod checks;
mod clipboard;
pub mod create;
mod erase;
mod history;
pub(crate) mod observe;
mod paste;
mod receipt;
mod transfer;

use crate::failure::{HostError, HostResult};
use crate::{
    AppResult,
    snapshot::{self, Bound},
};
pub use checks::check;
pub(crate) use clipboard::{acknowledge_recycle, cut_ids};
use file_policy::history::{History, Session};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::{Component, Path, Prefix},
};
use windows::Win32::Foundation::HWND;

pub use desktop_core::command::{Command, Outcome};
use desktop_core::command::{FileOperation, ResultItem};

type Validate<'a> = &'a dyn Fn() -> AppResult<()>;
type Running<'a> = Session<'a, history::Step>;

#[cfg(test)]
pub(crate) fn shortcut_target(path: &Path) -> AppResult<std::path::PathBuf> {
    transfer::read_link(path)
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

pub struct Operations {
    hwnd: HWND,
    live: bool,
    clip: clipboard::Clipboard,
    // Track one publication without retaining the Shell's data object.
    shell_cut: RefCell<Option<std::rc::Rc<clipboard::ShellCut>>>,
    paste_report: RefCell<Option<paste::Report>>,
    history: History<history::Step>,
    substitute: RefCell<Option<erase::Substitute>>,
}

impl Operations {
    pub fn new(hwnd: HWND, live: bool) -> AppResult<Self> {
        if live && crate::session::isolated() {
            return Err("隔离窗口不能接入系统文件操作".into());
        }
        Ok(Self {
            hwnd,
            live,
            clip: Default::default(),
            shell_cut: Default::default(),
            paste_report: RefCell::new(None),
            history: History::default(),
            substitute: RefCell::new(None),
        })
    }

    pub(crate) fn live(&self) -> bool {
        self.live
    }

    pub fn available(&self, cmd: Command, items: &[Bound], dir: &Bound) -> bool {
        let Ok(running) = self.enter() else {
            return false;
        };
        cmd.operation(items, dir)
            .is_some_and(|op| self.can_execute(&op, &running))
    }

    fn can_execute(&self, operation: &FileOperation<'_, Bound>, running: &Running<'_>) -> bool {
        match operation {
            FileOperation::Publish { items, .. } => unique(items),
            FileOperation::Rename(item) => unique(std::slice::from_ref(*item)),
            FileOperation::Paste { dir, .. } => {
                dir.version.is_some_and(|v| v.is_directory()) && local(dir) && self.can_paste()
            }
            FileOperation::Erase { items, .. } => {
                (self.live || self.substitute.borrow().is_some()) && unique(items)
            }
            FileOperation::Replay(cmd) => running.offer(*cmd).is_some(),
        }
    }

    fn enter(&self) -> AppResult<Running<'_>> {
        self.history.enter().ok_or_else(|| "操作正在进行中".into())
    }

    pub fn clear_history(&self) {
        self.history.invalidate();
    }

    pub fn execute(
        &self,
        cmd: Command,
        items: &[Bound],
        dir: &Bound,
        rename: Option<&str>,
        check: Validate<'_>,
    ) -> HostResult<Outcome> {
        let running = self.enter()?;
        self.paste_report.take();
        let operation = cmd
            .operation(items, dir)
            .filter(|op| self.can_execute(op, &running))
            .ok_or("当前选择或位置不可操作")?;
        let gate = || self.validate_operation(check);
        gate()?;
        match operation {
            FileOperation::Publish { items, cut } => {
                self.publish(items, cut, &gate).map_err(Into::into)
            }
            FileOperation::Paste { dir, link } => self.paste(dir, link, &gate),
            FileOperation::Erase { items, permanent } => self.erase(items, permanent, &gate),
            FileOperation::Rename(item) => self.rename(item, rename.ok_or("未指定名称")?, &gate),
            FileOperation::Replay(cmd) => self.replay(running, cmd, &gate).map_err(Into::into),
        }
    }

    fn validate_operation(&self, check: Validate<'_>) -> AppResult<()> {
        check()?;
        if self.history.invalidated() {
            return Err("操作已失效".into());
        }
        Ok(())
    }

    fn rename(&self, item: &Bound, name: &str, check: Validate<'_>) -> HostResult<Outcome> {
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
            return Err(HostError::StaleItem("项目已改变"));
        }
        create::rename(&parent, item, name)?;
        self.history.forget();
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
        self.history.remember(batch);
        Ok(Outcome::done(1))
    }
}

fn same(a: &Bound, b: &Bound) -> bool {
    a.version
        .zip(b.version)
        .is_some_and(|(a, b)| a.same_file(&b))
}
