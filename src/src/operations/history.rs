//! Host receipts and commit-time verification for file history.
use super::*;
use file_policy::{
    history::{Blocked, Receipt},
    paste::Inverse,
};
use paste::{Commit, Plan};
use std::{
    fs::File,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::PathBuf,
};
use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};

#[cfg(test)]
mod tests;

pub(super) type Batch = file_policy::history::Batch<Step>;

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

impl Receipt for Step {
    fn kind(&self) -> Command {
        self.kind
    }

    fn valid(&self) -> bool {
        self.current().is_some()
    }

    fn vacant(&self) -> bool {
        self.target().is_none_or(|t| vacant(&t.path))
    }
}

impl Operations {
    pub(super) fn paste_step(&self, plan: &Plan, result: &Commit, dst: &Bound) -> Option<Step> {
        match result.inverse(plan.action.effect)? {
            Inverse::MoveBack => {
                if plan.source.version != dst.version {
                    return None;
                }
                Step::relocate(
                    Command::Cut,
                    dst.clone(),
                    plan.parent.clone(),
                    Path::new(&plan.source.source),
                )
            }
            Inverse::Recycle(kind) => {
                if !self.live && self.substitute.borrow().is_none() {
                    return None;
                }
                Step::new(kind, dst.clone(), Action::Recycle)
            }
        }
    }

    pub fn observe_history(&self, rows: &[snapshot::Entry]) {
        // Only inline renames necessarily refer to a visible desktop row.
        // A paste can target an entirely different directory.
        self.history.observe(|step| {
            step.kind != Command::Rename
                || rows
                    .iter()
                    .any(|e| e.item.source == step.item.source && e.version == step.item.version)
        });
    }

    pub(crate) fn history_kind(&self, cmd: Command) -> Option<Command> {
        self.enter().ok()?.offer(cmd)
    }

    pub(crate) fn history_error(&self, cmd: Command) -> &'static str {
        match self.history.blocked(cmd) {
            Blocked::Occupied => "原位置已被占用，请处理同名项目后重试",
            Blocked::Unavailable => {
                "无法安全恢复。需有效回执和未变更的本地文件或空文件夹，不支持跨卷移动"
            }
            Blocked::Empty => "没有可恢复的操作",
        }
    }

    pub(super) fn replay(
        &self,
        running: Running<'_>,
        cmd: Command,
        check: Validate<'_>,
    ) -> AppResult<Outcome> {
        replay_with(running, cmd, check, |step, gate| step.apply(self, gate))
    }
}

fn replay_with(
    running: Running<'_>,
    cmd: Command,
    check: Validate<'_>,
    mut apply: impl FnMut(&Step, Validate<'_>) -> AppResult<(ResultItem, Option<Step>)>,
) -> AppResult<Outcome> {
    running
        .replay(
            cmd,
            || check().is_ok(),
            |step, gate| {
                apply(step, &|| {
                    gate().then_some(()).ok_or_else(|| "操作已取消".into())
                })
            },
        )
        .ok_or_else(|| "操作记录已失效".into())
}
