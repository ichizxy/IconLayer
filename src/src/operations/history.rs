//! One command, one private batch. Failed preconditions keep a step
//! retryable. Only its verified inverse can ever run in the other direction.
use super::*;
use paste::{Commit, Effect, Plan};
use std::{
    fs::File,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::PathBuf,
};
use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};

#[cfg(test)]
mod tests;

#[derive(Default, Clone)]
pub(super) struct Batch {
    redo: bool,
    pending: Vec<Rc<Step>>,
    reversed: Vec<Rc<Step>>,
    unavailable: usize,
}

impl Batch {
    pub(super) fn add(&mut self, step: Option<Step>) {
        if let Some(step) = step {
            self.pending.push(Rc::new(step));
        } else {
            self.unavailable += 1;
        }
    }

    fn turn(&mut self) {
        // Do not re-run a successful prefix if a later item was blocked.
        if self.pending.is_empty() && !self.reversed.is_empty() {
            self.pending = std::mem::take(&mut self.reversed);
            self.pending.reverse();
            self.redo = !self.redo;
        }
    }

    fn kind(&self) -> Option<Command> {
        let first = self.pending.first()?.kind;
        Some(if self.pending.iter().all(|s| s.kind == first) {
            first
        } else {
            Command::Paste
        })
    }
}

// Last-write time alone is not a change token: an editor can preserve
// it while replacing the bytes. Deny active writers and require a stable
// filesystem change time in addition to the full original Stamp.
fn lease(item: &Bound) -> Option<(File, i64)> {
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0 | FILE_READ_DATA.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .custom_flags(
            (FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
                .0,
        )
        .open(&item.source)
        .ok()?;
    let mut info = FILE_BASIC_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileBasicInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
        .ok()?;
    }
    (info.ChangeTime != 0 && local(item) && snapshot::stamp(&item.source) == item.version)
        .then_some((file, info.ChangeTime))
}

struct Target {
    dir: Bound,
    path: PathBuf,
}

impl Target {
    fn valid(&self) -> bool {
        self.path.parent() == Some(Path::new(&self.dir.source)) && local(&self.dir)
    }
}

enum Action {
    Move(Target),
    Recycle,
    Restore(Target, erase::Bin),
}

pub(super) struct Step {
    kind: Command,
    item: Bound,
    change: i64,
    action: Action,
}

impl Step {
    fn new(kind: Command, item: Bound, action: Action) -> Option<Self> {
        let (_guard, change) = lease(&item)?;
        // Never adopt an existing tree as an owned copy or inspect the
        // contents of a bin. For restore, emptiness was checked at source.
        if kind != Command::Rename
            && !matches!(action, Action::Restore(..))
            && !erase::empty_if_folder(&item)
        {
            return None;
        }
        Some(Self {
            kind,
            item,
            change,
            action,
        })
    }

    pub(super) fn relocate(kind: Command, item: Bound, dir: Bound, path: &Path) -> Option<Self> {
        Self::new(
            kind,
            item,
            Action::Move(Target {
                dir,
                path: path.into(),
            }),
        )
    }

    pub(super) fn restore(
        kind: Command,
        original: &Bound,
        dir: Bound,
        bin: erase::Bin,
    ) -> Option<Self> {
        if bin.item.version != original.version {
            return None;
        }
        bin.provider().ok()?;
        Self::new(
            kind,
            bin.item.clone(),
            Action::Restore(
                Target {
                    dir,
                    path: PathBuf::from(&original.source),
                },
                bin,
            ),
        )
    }

    fn target(&self) -> Option<&Target> {
        match &self.action {
            Action::Move(target) | Action::Restore(target, _) => Some(target),
            Action::Recycle => None,
        }
    }

    fn current(&self) -> Option<File> {
        let (guard, change) = lease(&self.item)?;
        (self.change == change && self.target().is_none_or(Target::valid)).then_some(guard)
    }

    fn vacant(&self) -> bool {
        self.target().is_none_or(|t| vacant(&t.path))
    }

    fn observed(&self, rows: Option<&[snapshot::Entry]>) -> bool {
        if self.current().is_none() {
            return false;
        }
        // Only inline renames necessarily refer to a visible desktop row.
        // A paste can target an entirely different directory.
        if self.kind != Command::Rename {
            return true;
        }
        self.vacant()
            && rows.is_none_or(|rows| {
                rows.iter()
                    .any(|e| e.item.source == self.item.source && e.version == self.item.version)
                    && !rows.iter().any(|e| {
                        self.target()
                            .is_some_and(|t| Path::new(&e.item.source) == t.path)
                    })
            })
    }

    fn apply(
        &self,
        ops: &Operations,
        check: Validate<'_>,
    ) -> AppResult<(ResultItem, Option<Self>)> {
        let item = &self.item;
        let _lease = self.current().ok_or("文件已变化")?;
        let _destination = self
            .target()
            .map(|t| transfer::guard_directory(&t.dir))
            .transpose()?;
        let occupied = Cell::new(false);
        let ready = || {
            check()?;
            if self.current().is_none() {
                return Err("项目已变化".into());
            }
            // Only an observed occupant is an item-level conflict. An
            // inaccessible name must not let later steps run.
            if let Some(target) = self.target() {
                match target.path.symlink_metadata() {
                    Ok(_) => {
                        occupied.set(true);
                        return Err("原位置已被占用".into());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.to_string()),
                }
            }
            // A handle move already holds DELETE access here. A second
            // directory lock denying delete would reject our own operation.
            if self.kind != Command::Rename
                && !matches!(self.action, Action::Restore(..))
                && item.version.is_some_and(|s| s.is_directory())
                && !std::fs::read_dir(&item.source).is_ok_and(|mut d| d.next().is_none())
            {
                return Err("文件夹已不为空".into());
            }
            Ok(())
        };
        match self.commit(ops, &ready) {
            Err(_) if occupied.get() => Ok((ResultItem::Failed, None)),
            result => result,
        }
    }

    fn commit(
        &self,
        ops: &Operations,
        ready: Validate<'_>,
    ) -> AppResult<(ResultItem, Option<Self>)> {
        let item = &self.item;
        match &self.action {
            Action::Restore(target, bin) => {
                let (status, restored) = bin.restore(&target.dir, &target.path, ready)?;
                Ok((
                    status,
                    restored.and_then(|item| Self::new(self.kind, item, Action::Recycle)),
                ))
            }
            Action::Recycle => {
                let parent = item.parent_directory()?;
                let _source = transfer::guard_directory(&parent)?;
                let (status, bin) = ops.dispose(&parent, item, false, ready)?;
                Ok((
                    status,
                    bin.and_then(|bin| Self::restore(self.kind, item, parent, bin)),
                ))
            }
            Action::Move(target) => {
                let parent = item.parent_directory()?;
                let _source = transfer::guard_directory(&parent)?;
                match transfer::move_bound(item, &target.dir, &target.path, ready)? {
                    Commit::Done(dst) if dst.version == item.version => Ok((
                        ResultItem::Complete,
                        Self::relocate(self.kind, dst, parent, Path::new(&item.source)),
                    )),
                    _ => Ok((ResultItem::Uncertain, None)),
                }
            }
        }
    }
}

impl Operations {
    pub(super) fn paste_step(&self, plan: &Plan, result: &Commit, dst: &Bound) -> Option<Step> {
        if plan.effect == Effect::Move {
            if plan.source.version != dst.version {
                return None;
            }
            return Step::relocate(
                Command::Cut,
                dst.clone(),
                plan.parent.clone(),
                Path::new(&plan.source.source),
            );
        }
        // A completed cross-volume cut retired the source. Recycling its
        // only remaining copy would be data loss, never an undo.
        if (plan.effect == Effect::CrossVolume && !matches!(result, Commit::CopiedOnly(..)))
            || (!self.live && self.substitute.borrow().is_none())
        {
            return None;
        }
        let kind = if plan.effect == Effect::Link {
            Command::PasteLink
        } else {
            Command::Copy
        };
        Step::new(kind, dst.clone(), Action::Recycle)
    }

    pub(super) fn remember(&self, batch: Batch) {
        if !self.invalidated.get() {
            self.history.replace(Some(Rc::new(batch)));
        }
    }

    fn owns(&self, batch: &Rc<Batch>) -> bool {
        self.history
            .borrow()
            .as_ref()
            .is_some_and(|h| Rc::ptr_eq(h, batch))
    }

    fn refresh_history(&self, rows: Option<&[snapshot::Entry]>) -> Option<Rc<Batch>> {
        let before = self.history.borrow().clone()?;
        let mut next = (*before).clone();
        next.pending.retain(|step| step.observed(rows));
        if !self.owns(&before) {
            return None;
        }
        if next.pending.len() == before.pending.len() {
            return Some(before);
        }
        next.unavailable += before.pending.len() - next.pending.len();
        next.turn();
        let next = Rc::new(next);
        self.history.replace(Some(next.clone()));
        Some(next)
    }

    pub fn observe_history(&self, snapshot: &[snapshot::Entry]) {
        self.refresh_history(Some(snapshot));
    }

    pub(super) fn history_for(&self, cmd: Command) -> Option<Rc<Batch>> {
        let batch = self.refresh_history(None)?;
        (batch.redo == (cmd == Command::Redo) && batch.pending.iter().any(|s| s.vacant()))
            .then_some(batch)
    }

    pub(crate) fn history_kind(&self, cmd: Command) -> Option<Command> {
        let _guard = self.enter().ok()?;
        if !matches!(cmd, Command::Undo | Command::Redo) {
            return None;
        }
        self.history_for(cmd)?.kind()
    }

    pub(crate) fn history_error(&self, cmd: Command) -> &'static str {
        match self.history.borrow().as_deref() {
            Some(h) if h.redo == (cmd == Command::Redo) && !h.pending.is_empty() => {
                "原位置已被占用，请处理同名项目后重试"
            }
            Some(h) if h.unavailable > 0 => {
                "无法安全恢复。需有效回执和未变更的本地文件或空文件夹，不支持跨卷移动"
            }
            _ => "没有可恢复的操作",
        }
    }

    pub(super) fn replay(&self, cmd: Command, check: Validate<'_>) -> AppResult<Outcome> {
        self.replay_with(cmd, check, |step, gate| step.apply(self, gate))
    }

    fn replay_with(
        &self,
        cmd: Command,
        check: Validate<'_>,
        mut apply: impl FnMut(&Step, Validate<'_>) -> AppResult<(ResultItem, Option<Step>)>,
    ) -> AppResult<Outcome> {
        let batch = self.history_for(cmd).ok_or("操作记录已失效")?;
        let mut next = Batch {
            redo: batch.redo,
            reversed: batch.reversed.clone(),
            ..Batch::default()
        };
        let mut out = Outcome {
            failed: batch.unavailable,
            ..Outcome::default()
        };
        let denied = Cell::new(false);
        let gate = || {
            if denied.get() || check().is_err() || !self.owns(&batch) {
                denied.set(true);
                Err("操作已取消".into())
            } else {
                Ok(())
            }
        };
        for (index, step) in batch.pending.iter().enumerate() {
            let Ok((result, inverse)) = gate().and_then(|()| apply(step, &gate)) else {
                // Err stops the provider batch. No commit was observed;
                // retain the current step and untouched tail for a fresh lease.
                if denied.get() {
                    out.cancelled = true;
                } else {
                    out.failed += 1;
                }
                next.pending.extend_from_slice(&batch.pending[index..]);
                break;
            };
            out.add(result);
            if matches!(result, ResultItem::Failed | ResultItem::Cancelled) {
                next.pending.push(step.clone());
            } else if let Some(inverse) = inverse {
                next.reversed.push(Rc::new(inverse));
            }
            if !matches!(result, ResultItem::Complete | ResultItem::Failed) {
                next.pending.extend_from_slice(&batch.pending[index + 1..]);
                break;
            }
        }
        next.turn();
        if self.owns(&batch) {
            self.remember(next);
        }
        Ok(out)
    }
}
