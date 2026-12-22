//! Plan the whole paste before the first write. Only a move can narrow
//! the selection to items that definitely did not commit.
mod dialog;
mod files;
mod progress;
#[cfg(test)]
mod tests;

use super::*;
use dialog::{Choice, Question};
use file_policy::names::{PasteSuffix, paste_suffix};
use file_policy::paste::{Action, Batch, Blocked, Effect, Mode, Name};
pub(super) use progress::Progress;
use std::{fs::File, path::PathBuf};

pub(super) type Commit = file_policy::paste::Commit<Bound, String>;
type Retire = fn(&File) -> AppResult<()>;
type Volume<'a> = &'a dyn Fn(&Bound) -> HostResult<u64>;

struct TransferHost<'a> {
    volume: Volume<'a>,
    review: &'a dyn Fn(Question) -> AppResult<Choice>,
    retire: Retire,
}

pub(super) struct Plan {
    pub source: Bound,
    pub parent: Bound,
    pub target: PathBuf,
    pub action: Action,
}

#[derive(Default)]
pub(super) struct Report {
    pub items: Vec<(Plan, Commit)>,
    pending: usize,
}

impl Report {
    fn details(&self) -> String {
        let mut rows = Vec::new();
        if self.pending > 0 {
            rows.push(format!("再次粘贴只处理未执行的 {} 项。", self.pending));
        }
        for (plan, result) in &self.items {
            let (state, target) = match result {
                Commit::Done(dst) | Commit::Renamed(dst) => (
                    match plan.action.effect {
                        Effect::Move | Effect::CrossVolume => "已移动",
                        Effect::CopyInstead => "已复制，保留原件",
                        Effect::Link => "已创建快捷方式",
                        Effect::Copy => "已复制",
                    }
                    .to_string(),
                    Path::new(&dst.source),
                ),
                Commit::CopiedOnly(dst, reason) => (
                    format!("已复制，原件未移动：{reason}"),
                    Path::new(&dst.source),
                ),
                Commit::Failed(reason) => (format!("失败：{reason}"), plan.target.as_path()),
                Commit::Skipped => ("已跳过重名项".into(), plan.target.as_path()),
                Commit::Unattempted(reason) => {
                    let reason = match reason {
                        Blocked::Cancelled => "操作已取消",
                        Blocked::Uncertain => "上一项结果未确认",
                        Blocked::Denied(error) => error,
                    };
                    (format!("未尝试：{reason}"), plan.target.as_path())
                }
                Commit::Uncertain(reason) => (format!("请核对：{reason}"), plan.target.as_path()),
                Commit::Aborted => ("已停止，请核对目标".into(), plan.target.as_path()),
                Commit::Cancelled => ("已取消".into(), plan.target.as_path()),
            };
            rows.push(format!(
                "{state}\r\n{}\r\n→ {}",
                Path::new(&plan.source.source).display(),
                target.display()
            ));
        }
        rows.join("\r\n\r\n")
    }
}

fn spare(
    src: &Bound,
    dir: &Path,
    action: Action,
    reserved: &HashSet<String>,
) -> AppResult<PathBuf> {
    let from = Path::new(&src.source);
    let name = from.file_name().ok_or("无效的源")?;
    let directory = src.version.is_some_and(|v| v.is_directory());
    for n in 1.. {
        let (base, suffix, extension) = match paste_suffix(action, directory, n) {
            PasteSuffix::AfterLeaf(suffix) => (name, suffix, None),
            PasteSuffix::BeforeExtension(suffix) => {
                (from.file_stem().unwrap_or(name), suffix, from.extension())
            }
        };
        let mut leaf = base.to_owned();
        leaf.push(suffix);
        if let Some(ext) = extension {
            leaf.push(".");
            leaf.push(ext);
        }
        let path = dir.join(leaf);
        if !reserved.contains(&Operations::display_path(&path)?.to_uppercase()) {
            match path.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(path),
                Err(e) => return Err(e.to_string()),
                Ok(_) => (),
            }
        }
    }
    unreachable!()
}

fn plan(
    items: &[Bound],
    cut: bool,
    dir: &Bound,
    link: bool,
    host: &TransferHost,
    progress: &Progress,
) -> HostResult<(Mode, Vec<Plan>)> {
    let folder = Path::new(&dir.source);
    Operations::display_path(folder)?;
    let mode = Mode::prepare(cut, link, || (host.volume)(dir))?;
    let mut reserved = HashSet::new();
    let mut plans = Vec::with_capacity(items.len());
    for src in items {
        let path = Path::new(&src.source);
        Operations::display_path(path)?;
        progress.tick("正在准备粘贴", path, plans.len() as u64, items.len() as u64)?;
        let parent = src.parent_directory()?;
        let mut action = mode
            .plan(
                same(&parent, dir),
                || (host.volume)(src),
                || files::movable(src),
            )?
            .ok_or_else(|| format!("源和目标位置相同：{}", path.display()))?;
        // Original names have priority over every generated alternative.
        // Among equal originals the first source still claims the name.
        let target = folder.join(path.file_name().ok_or("无效的源")?);
        if action.name == Name::Original
            && (!vacant(&target)
                || !reserved.insert(Operations::display_path(&target)?.to_uppercase()))
        {
            action.name = Name::Conflict;
        }
        plans.push(Plan {
            source: src.clone(),
            parent,
            target,
            action,
        });
    }
    for (index, plan) in plans.iter_mut().enumerate() {
        if plan.action.name != Name::Original {
            progress.tick(
                "正在检查重名项",
                &plan.target,
                index as u64,
                items.len() as u64,
            )?;
            plan.target = spare(&plan.source, folder, plan.action, &reserved)?;
            reserved.insert(Operations::display_path(&plan.target)?.to_uppercase());
        }
    }
    Ok((mode, plans))
}

fn approve(mode: Mode, plans: &mut [Plan], external: bool, host: &TransferHost) -> AppResult<bool> {
    let conflicts = plans
        .iter()
        .filter(|p| p.action.name == Name::Conflict)
        .map(|p| {
            format!(
                "{}\r\n→ {}",
                Path::new(&p.source.source).display(),
                p.target.display()
            )
        })
        .collect::<Vec<_>>();
    if !conflicts.is_empty() {
        let title = format!(
            "{} 项中有 {} 项重名 · 保留两者将使用新名称",
            plans.len(),
            conflicts.len()
        );
        let text = conflicts.join("\r\n\r\n");
        match (host.review)(Question {
            title: &title,
            text: &text,
            accept: Some("保留两者"),
            skip: true,
        })? {
            Choice::Cancel => return Ok(false),
            Choice::Skip => {
                for p in plans.iter_mut().filter(|p| p.action.name == Name::Conflict) {
                    p.action.name = Name::Skipped;
                    p.target
                        .set_file_name(Path::new(&p.source.source).file_name().ok_or("无效的源")?);
                }
            }
            Choice::Accept => (),
        }
    }
    let Some(review) = mode.confirmation(external, plans.iter().map(|p| p.action)) else {
        return Ok(true);
    };
    let mut rows = Vec::new();
    if external {
        rows.push(format!(
            "剪切后原项目可能已更换。确认以下路径当前的 {} 项？",
            review.count
        ));
    }
    if review.cross_volume {
        rows.push("跨卷文件核对副本后移除原件。无法安全移动的项目仅复制。".to_string());
    }
    for p in plans.iter().filter(|p| p.action.name != Name::Skipped) {
        let action = if p.action.effect == Effect::CopyInstead {
            "仅复制，保留原件"
        } else {
            "移动"
        };
        rows.push(format!(
            "{action}：{}\r\n→ {}",
            Path::new(&p.source.source).display(),
            p.target.display()
        ));
    }
    let accept = if review.copy_only {
        "仅复制"
    } else {
        "确认移动"
    };
    Ok((host.review)(Question {
        title: "确认粘贴",
        text: &rows.join("\r\n\r\n"),
        accept: Some(accept),
        skip: false,
    })? == Choice::Accept)
}

fn execute(plan: &Plan, dir: &Bound, progress: &Progress, retire: Retire) -> AppResult<Commit> {
    let src = &plan.source;
    let _parent = transfer::guard_directory(&plan.parent)?;
    let _dst = transfer::guard_directory(dir)?;
    let path = &plan.target;
    if !vacant(path) {
        return Err("目标已存在".into());
    }
    if plan.action.effect == Effect::Link {
        return transfer::link(src, dir, path, progress);
    }
    let directory = src.version.is_some_and(|v| v.is_directory());
    if directory {
        for ancestor in Path::new(&dir.source).ancestors() {
            if same(src, &Bound::directory(ancestor)?) {
                return Err("不能传输至自身".into());
            }
        }
    }
    if plan.action.effect == Effect::Move {
        transfer::move_bound(src, dir, path, &|| progress.check().map_err(String::from))
    } else if directory {
        transfer::copy_folder(src, dir, path, progress, transfer::perform)
    } else {
        files::copy(
            src,
            dir,
            path,
            plan.action.effect == Effect::CrossVolume,
            progress,
            retire,
        )
    }
}

impl Operations {
    pub(super) fn paste(
        &self,
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
    ) -> HostResult<Outcome> {
        self.paste_with_volume(dir, link, check, &transfer::volume)
    }

    pub(super) fn paste_with_volume(
        &self,
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        volume: Volume,
    ) -> HostResult<Outcome> {
        let offer = self.offer()?;
        self.run_paste(
            &offer,
            dir,
            link,
            check,
            TransferHost {
                volume,
                review: &|q| self.review(q),
                retire: erase::retire,
            },
        )
    }

    fn review(&self, q: Question) -> AppResult<Choice> {
        if self.live {
            dialog::show(self.hwnd, q)
        } else if q.skip {
            Ok(Choice::Skip)
        } else {
            Ok(Choice::Cancel)
        }
    }

    pub(crate) fn confirm_recycle_drop(&self, items: &[Bound]) -> bool {
        self.review_recycle_drop(items, |question| self.review(question))
    }

    fn review_recycle_drop(
        &self,
        items: &[Bound],
        ask: impl FnOnce(Question) -> AppResult<Choice>,
    ) -> bool {
        let Ok(_running) = self.enter() else {
            return false;
        };
        let current = || {
            !self.history.invalidated()
                && unique(items)
                && items
                    .iter()
                    .all(|item| snapshot::stamp(&item.source) == item.version)
        };
        if !current() {
            return false;
        }
        let Ok(paths) = items
            .iter()
            .map(|item| Self::display_path(Path::new(&item.source)))
            .collect::<AppResult<Vec<_>>>()
        else {
            return false;
        };
        let decision = ask(Question {
            title: &format!("将这 {} 项移到回收站？", items.len()),
            text: &paths.join("\r\n"),
            accept: Some("移到回收站"),
            skip: false,
        });
        matches!(decision, Ok(Choice::Accept)) && current()
    }

    // A drag is an independent immutable selection. Never manufacture a
    // clipboard offer, acknowledge an OLE move or invalidate another cut.
    pub(crate) fn drop_copy(
        &self,
        items: &[Bound],
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
    ) -> HostResult<Outcome> {
        self.drop_copy_with(items, dir, link, check, execute)
    }

    pub(super) fn drop_copy_with(
        &self,
        items: &[Bound],
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        execute: impl FnMut(&Plan, &Bound, &Progress, Retire) -> AppResult<Commit>,
    ) -> HostResult<Outcome> {
        let _running = self.enter()?;
        self.paste_report.take();
        self.validate_operation(check)?;
        if !unique(items) || !local(dir) || !dir.version.is_some_and(|s| s.is_directory()) {
            return Err("项目或目标位置已变化".into());
        }
        #[cfg(test)]
        self.exercise_drop_modal(check)?;
        self.run_transfer(
            (items, None),
            dir,
            link,
            &|| self.validate_operation(check),
            TransferHost {
                volume: &transfer::volume,
                review: &|q| self.review(q),
                retire: |_| Err("复制不能移除原件".into()),
            },
            execute,
        )
    }

    // A plan contributes one report row even when skipped or cancelled.
    // Preserve that ordinal before filtering out the missing receipts.
    pub(crate) fn indexed_paste_targets(&self) -> Vec<(usize, Bound)> {
        self.paste_report
            .borrow()
            .iter()
            .flat_map(|report| {
                report
                    .items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, (_, commit))| {
                        commit.target().cloned().map(|target| (index, target))
                    })
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn paste_targets(&self) -> Vec<Bound> {
        self.indexed_paste_targets()
            .into_iter()
            .map(|(_, target)| target)
            .collect()
    }

    pub(super) fn paste_offer(
        &self,
        offer: &clipboard::Offer,
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        volume: Volume,
        confirm: &dyn Fn(&str) -> bool,
    ) -> HostResult<Outcome> {
        if self.live {
            return Err("需要隔离测试".into());
        }
        self.run_paste(
            offer,
            dir,
            link,
            check,
            TransferHost {
                volume,
                review: &|q| {
                    Ok(if confirm(q.text) {
                        Choice::Accept
                    } else {
                        Choice::Cancel
                    })
                },
                retire: |_| Err("测试不移除原件".into()),
            },
        )
    }

    fn run_paste(
        &self,
        offer: &clipboard::Offer,
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        host: TransferHost,
    ) -> HostResult<Outcome> {
        self.run_transfer((&offer.items, Some(offer)), dir, link, check, host, execute)
    }

    fn run_transfer(
        &self,
        (items, offer): (&[Bound], Option<&clipboard::Offer>),
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        host: TransferHost,
        mut execute: impl FnMut(&Plan, &Bound, &Progress, Retire) -> AppResult<Commit>,
    ) -> HostResult<Outcome> {
        self.paste_report.take();
        let cut = match offer {
            Some(o) => o.cut().ok_or(clipboard::UNKNOWN_EFFECT)?,
            None => false,
        };
        let current = || offer.is_none_or(|o| self.offer_current(o));
        let revoke = || {
            if let Some(offer) = offer {
                offer.revoke();
            }
        };
        let ready = || {
            check()?;
            if !current() {
                return Err("剪贴板已改变".into());
            }
            dir.validate()
        };
        let progress = Progress::new(self.live.then_some(self.hwnd), &ready);
        progress.check()?;
        let planning = plan(items, cut, dir, link, &host, &progress);
        if progress.stopped() {
            revoke();
            return Ok(Outcome::cancelled(items.len()));
        }
        let (mode, mut plans) = planning?;
        progress.pause();
        if !approve(
            mode,
            &mut plans,
            offer.is_some_and(|o| o.is_external()),
            &host,
        )? {
            // Cancel dismisses this plan, not the user's Copy/Cut. Keep the
            // original lease (never recapture paths) only if it survived
            // the modal loop. A later Paste plans and confirms from scratch.
            if !unique(items) || progress.check().is_err() {
                revoke();
            }
            return Ok(Outcome::cancelled(items.len()));
        }
        if !unique(items) {
            revoke();
            return Err("确认期间源已变化，请重新选择".into());
        }
        let mut batch = Batch::new(mode, items.len());
        let mut report = Report::default();
        let mut history = history::Batch::default();
        for plan in plans {
            let result = batch.step(
                plan.action,
                || {
                    progress.tick(
                        "正在粘贴",
                        &plan.target,
                        report.items.len() as u64,
                        items.len() as u64,
                    )?;
                    progress.check().map_err(String::from)
                },
                || execute(&plan, dir, &progress, host.retire),
                || progress.stopped(),
                || local(&plan.source).then(|| plan.source.clone()),
            );
            // Seal the actual output before another item can pump messages.
            if let Some(dst) = result.target() {
                history.add(self.paste_step(&plan, &result, dst));
            }
            report.items.push((plan, result));
        }
        progress.pause();
        let out = batch.outcome();
        if let Some(offer) = offer {
            report.pending =
                self.clip
                    .finish(offer, batch, current, unique, clipboard::acknowledge_move);
        }
        if out.changed() {
            self.history.remember(history);
        }
        self.paste_report.replace(Some(report));
        Ok(out)
    }

    pub(crate) fn show_paste_report(&self, out: &Outcome) -> AppResult<bool> {
        let Some(report) = self.paste_report.take() else {
            return Ok(false);
        };
        if !out.needs_report() {
            return Ok(false);
        }
        let text = report.details();
        if !self.live {
            return Err(text);
        }
        let title = format!("粘贴 · 已完成 {} 项", out.completed);
        dialog::show(
            self.hwnd,
            Question {
                title: &title,
                text: &text,
                accept: None,
                skip: false,
            },
        )?;
        Ok(true)
    }
}

#[cfg(test)]
enum DropProbe {
    Modal(bool),
    Interrupt(Box<dyn FnOnce()>),
}

#[cfg(test)]
thread_local! {
    static DROP_MODAL: Cell<Option<(HWND, DropProbe)>> = const { Cell::new(None) };
}

#[cfg(test)]
impl Operations {
    pub(crate) fn next_drop_modal(&self, progress: bool) {
        self.arm_drop(DropProbe::Modal(progress));
    }

    pub(crate) fn next_drop_interrupt(&self, interrupt: impl FnOnce() + 'static) {
        self.arm_drop(DropProbe::Interrupt(Box::new(interrupt)));
    }

    fn arm_drop(&self, probe: DropProbe) {
        assert!(crate::session::isolated() && !self.live && self.substitute.borrow().is_some());
        assert!(DROP_MODAL.replace(Some((self.hwnd, probe))).is_none());
    }

    fn exercise_drop_modal(&self, check: Validate<'_>) -> AppResult<()> {
        use windows::Win32::UI::{
            Input::KeyboardAndMouse::{GetActiveWindow, GetFocus},
            WindowsAndMessaging::*,
        };
        fn focused_dialog(owner: HWND) -> Option<HWND> {
            unsafe {
                let active = GetActiveWindow();
                (GetWindow(active, GW_OWNER) == Ok(owner)
                    && GetAncestor(GetFocus(), GA_ROOT) == active)
                    .then_some(active)
            }
        }
        let Some((owner, probe)) = DROP_MODAL.take() else {
            return Ok(());
        };
        if owner != self.hwnd
            || self.live
            || !crate::session::isolated()
            || self.substitute.borrow().is_none()
        {
            return Err("需要隔离投放夹具".into());
        }
        let progress = match probe {
            DropProbe::Modal(progress) => progress,
            DropProbe::Interrupt(interrupt) => {
                interrupt();
                return check();
            }
        };
        if progress {
            let validate = || check().map_err(HostError::from);
            let ui = Progress::new(Some(owner), &validate);
            std::thread::sleep(std::time::Duration::from_millis(275));
            ui.tick("正在复制", Path::new("a.txt"), 1, 2)?;
            let mut focused = false;
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(75));
                ui.tick("正在复制", Path::new("a.txt"), 1, 2)?;
                if focused_dialog(owner).is_some() {
                    focused = true;
                    break;
                }
            }
            ui.pause();
            if !focused {
                return Err("进度窗口未取得焦点".into());
            }
        } else {
            unsafe extern "system" fn approve(owner: HWND, _: u32, timer: usize, _: u32) {
                unsafe {
                    if let Some(hwnd) = focused_dialog(owner)
                        && let Ok(button) = GetDlgItem(Some(hwnd), IDYES.0)
                    {
                        let _ = KillTimer(Some(owner), timer);
                        SendMessageW(button, BM_CLICK, None, None);
                    }
                }
            }
            let timer = unsafe { SetTimer(Some(owner), 8751, 80, Some(approve)) };
            if timer == 0 {
                return Err("夹具计时器启动失败".into());
            }
            let decision = dialog::show(
                owner,
                Question {
                    title: "保留两者",
                    text: "a.txt → a - 副本.txt",
                    accept: Some("保留两者"),
                    skip: true,
                },
            );
            let _ = unsafe { KillTimer(Some(owner), timer) };
            if decision? != Choice::Accept {
                return Err("未确认夹具".into());
            }
        }
        check()
    }
}
