//! Plan the whole paste before the first write. Only a move can narrow
//! the selection to items that definitely did not commit.
mod dialog;
mod files;
mod progress;
#[cfg(test)]
mod tests;

use super::*;
use dialog::{Choice, Question};
pub(super) use progress::Progress;
use std::{fs::File, path::PathBuf};

type Retire = fn(&File) -> AppResult<()>;
type Volume<'a> = &'a dyn Fn(&Bound) -> AppResult<u64>;

struct Policy<'a> {
    volume: Volume<'a>,
    review: &'a dyn Fn(Question) -> AppResult<Choice>,
    retire: Retire,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    Link,
    Copy,
    Move,
    CrossVolume,
    CopyInstead,
}

pub(super) struct Plan {
    pub source: Bound,
    pub parent: Bound,
    pub target: PathBuf,
    pub effect: Effect,
    conflict: bool,
    skip: bool,
}

// Done/Renamed contain the exact, verified output, not a recapture from
// the requested name. Only these items are candidates for move history.
#[derive(Debug)]
pub(super) enum Commit {
    Done(Bound),
    Renamed(Bound),
    CopiedOnly(Bound, String),
    Failed(String),
    Uncertain(String),
    Skipped,
    Unattempted(String),
    Aborted,
    Cancelled,
}

impl Commit {
    pub(super) fn target(&self) -> Option<&Bound> {
        match self {
            Self::Done(dst) | Self::Renamed(dst) | Self::CopiedOnly(dst, _) => Some(dst),
            _ => None,
        }
    }

    pub(super) fn status(&self) -> ResultItem {
        match self {
            Self::Done(_) => ResultItem::Complete,
            Self::Renamed(_) => ResultItem::Renamed,
            Self::CopiedOnly(..) | Self::Failed(_) => ResultItem::Failed,
            Self::Uncertain(_) => ResultItem::Uncertain,
            Self::Skipped => ResultItem::Skipped,
            Self::Unattempted(_) => ResultItem::Unattempted,
            Self::Aborted => ResultItem::Aborted,
            Self::Cancelled => ResultItem::Cancelled,
        }
    }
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
                    match plan.effect {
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
                Commit::Unattempted(reason) => (format!("未尝试：{reason}"), plan.target.as_path()),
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
    link: bool,
    duplicate: bool,
    reserved: &HashSet<String>,
) -> AppResult<PathBuf> {
    let from = Path::new(&src.source);
    let name = from.file_name().ok_or("无效的源")?;
    let extension = !link && !src.version.is_some_and(|v| v.is_directory());
    for n in 1.. {
        let mut leaf = if extension {
            from.file_stem().unwrap_or(name)
        } else {
            name
        }
        .to_owned();
        if link {
            leaf.push(" - 快捷方式");
        } else if duplicate {
            leaf.push(" - 副本");
        }
        if !duplicate && !link {
            leaf.push(format!(" ({})", n + 1));
        } else if n > 1 {
            leaf.push(format!(" ({n})"));
        }
        if link {
            leaf.push(".lnk");
        } else if extension && let Some(ext) = from.extension() {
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
    policy: &Policy,
    progress: &Progress,
) -> AppResult<Vec<Plan>> {
    let folder = Path::new(&dir.source);
    Operations::display_path(folder)?;
    let target_volume = if cut { (policy.volume)(dir)? } else { 0 };
    let mut reserved = HashSet::new();
    let mut plans = Vec::with_capacity(items.len());
    for src in items {
        let path = Path::new(&src.source);
        Operations::display_path(path)?;
        progress.tick("正在准备粘贴", path, plans.len() as u64, items.len() as u64)?;
        let parent = src.parent_directory()?;
        let here = same(&parent, dir);
        if cut && here {
            return Err(format!("源和目标位置相同：{}", path.display()));
        }
        let effect = if link {
            Effect::Link
        } else if !cut {
            Effect::Copy
        } else if (policy.volume)(src)? == target_volume {
            Effect::Move
        } else if files::movable(src) {
            Effect::CrossVolume
        } else {
            Effect::CopyInstead
        };
        // Original names have priority over every generated alternative.
        // Among equal originals the first source still claims the name.
        let target = folder.join(path.file_name().ok_or("无效的源")?);
        let conflict = !link
            && !here
            && (!vacant(&target)
                || !reserved.insert(Operations::display_path(&target)?.to_uppercase()));
        plans.push(Plan {
            source: src.clone(),
            parent,
            target,
            effect,
            conflict,
            skip: false,
        });
    }
    for (index, plan) in plans.iter_mut().enumerate() {
        let here = same(&plan.parent, dir);
        if plan.conflict || link || here {
            progress.tick(
                "正在检查重名项",
                &plan.target,
                index as u64,
                items.len() as u64,
            )?;
            plan.target = spare(&plan.source, folder, link, here, &reserved)?;
            reserved.insert(Operations::display_path(&plan.target)?.to_uppercase());
        }
    }
    Ok(plans)
}

fn approve(plans: &mut [Plan], external: bool, policy: &Policy) -> AppResult<bool> {
    let conflicts = plans
        .iter()
        .filter(|p| p.conflict)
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
        match (policy.review)(Question {
            title: &title,
            text: &text,
            accept: Some("保留两者"),
            skip: true,
        })? {
            Choice::Cancel => return Ok(false),
            Choice::Skip => {
                for p in plans.iter_mut().filter(|p| p.conflict) {
                    p.skip = true;
                    p.target
                        .set_file_name(Path::new(&p.source.source).file_name().ok_or("无效的源")?);
                }
            }
            Choice::Accept => (),
        }
    }
    let active = plans.iter().filter(|p| !p.skip).collect::<Vec<_>>();
    let cross = active
        .iter()
        .any(|p| matches!(p.effect, Effect::CrossVolume | Effect::CopyInstead));
    if active.is_empty() || (!external && !cross) {
        return Ok(true);
    }
    let mut rows = Vec::new();
    if external {
        rows.push(format!(
            "剪切后原项目可能已更换。确认以下路径当前的 {} 项？",
            active.len()
        ));
    }
    if cross {
        rows.push("跨卷文件核对副本后移除原件。无法安全移动的项目仅复制。".to_string());
    }
    let mut copy_only = true;
    for p in active {
        let action = if p.effect == Effect::CopyInstead {
            "仅复制，保留原件"
        } else {
            copy_only = false;
            "移动"
        };
        rows.push(format!(
            "{action}：{}\r\n→ {}",
            Path::new(&p.source.source).display(),
            p.target.display()
        ));
    }
    let accept = if copy_only {
        "仅复制"
    } else {
        "确认移动"
    };
    Ok((policy.review)(Question {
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
    if plan.effect == Effect::Link {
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
    if plan.effect == Effect::Move {
        transfer::move_bound(src, dir, path, &|| progress.check())
    } else if directory {
        transfer::copy_folder(src, dir, path, progress, transfer::perform)
    } else {
        files::copy(
            src,
            dir,
            path,
            plan.effect == Effect::CrossVolume,
            progress,
            retire,
        )
    }
}

impl Operations {
    pub(super) fn paste(&self, dir: &Bound, link: bool, check: Validate<'_>) -> AppResult<Outcome> {
        self.paste_with_volume(dir, link, check, &transfer::volume)
    }

    pub(super) fn paste_with_volume(
        &self,
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        volume: Volume,
    ) -> AppResult<Outcome> {
        let offer = self.offer()?;
        self.run_paste(
            &offer,
            dir,
            link,
            check,
            Policy {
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
            !self.invalidated.get()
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
    ) -> AppResult<Outcome> {
        self.drop_copy_with(items, dir, link, check, execute)
    }

    pub(super) fn drop_copy_with(
        &self,
        items: &[Bound],
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        execute: impl FnMut(&Plan, &Bound, &Progress, Retire) -> AppResult<Commit>,
    ) -> AppResult<Outcome> {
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
            Policy {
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
    ) -> AppResult<Outcome> {
        if self.live {
            return Err("需要隔离测试".into());
        }
        self.run_paste(
            offer,
            dir,
            link,
            check,
            Policy {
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
        policy: Policy,
    ) -> AppResult<Outcome> {
        self.run_transfer(
            (&offer.items, Some(offer)),
            dir,
            link,
            check,
            policy,
            execute,
        )
    }

    fn run_transfer(
        &self,
        (items, offer): (&[Bound], Option<&clipboard::Offer>),
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        policy: Policy,
        mut execute: impl FnMut(&Plan, &Bound, &Progress, Retire) -> AppResult<Commit>,
    ) -> AppResult<Outcome> {
        self.paste_report.take();
        let cut = offer.is_some_and(|o| o.cut && !link);
        let current = || offer.is_none_or(|o| self.offer_current(o));
        let revoke = || {
            if let Some(offer) = offer {
                self.clip.finish(offer, vec![], false);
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
        let planning = plan(items, cut, dir, link, &policy, &progress);
        if progress.stopped() {
            revoke();
            return Ok(Outcome::cancelled(items.len()));
        }
        let mut plans = planning?;
        progress.pause();
        if !approve(
            &mut plans,
            cut && offer.is_some_and(|o| o.sequence.is_some()),
            &policy,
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
        let mut out = Outcome::batch(items.len());
        let mut report = Report::default();
        let mut history = history::Batch::default();
        let mut pending = Vec::new();
        let mut moved_all = cut;
        for plan in plans {
            let blocked = if out.cancelled {
                Some("操作已取消".into())
            } else if out.uncertain > 0 {
                Some("上一项结果未确认".into())
            } else {
                progress
                    .tick(
                        "正在粘贴",
                        &plan.target,
                        report.items.len() as u64,
                        items.len() as u64,
                    )
                    .and_then(|_| progress.check())
                    .err()
            };
            let result = if plan.skip {
                Commit::Skipped
            } else if let Some(reason) = blocked {
                Commit::Unattempted(reason)
            } else {
                match execute(&plan, dir, &progress, policy.retire) {
                    Ok(Commit::Done(dst)) if plan.conflict => Commit::Renamed(dst),
                    Ok(result) => result,
                    Err(_) if progress.stopped() => Commit::Cancelled,
                    Err(e) => Commit::Failed(e),
                }
            };
            out.add(result.status());
            out.copied_only += usize::from(matches!(result, Commit::CopiedOnly(..)));
            out.cancelled |= progress.stopped();
            if cut
                && !out.cancelled
                && matches!(
                    result,
                    Commit::Failed(_) | Commit::Skipped | Commit::Unattempted(_)
                )
                && local(&plan.source)
            {
                pending.push(plan.source.clone());
            }
            moved_all &= matches!(result, Commit::Done(_) | Commit::Renamed(_))
                && plan.effect != Effect::CopyInstead;
            // Seal the actual output before another item can pump messages.
            if let Some(dst) = result.target() {
                history.add(self.paste_step(&plan, &result, dst));
            }
            report.items.push((plan, result));
        }
        progress.pause();
        if let Some(offer) = offer {
            if out.cancelled || !current() {
                revoke();
            } else if cut {
                report.pending = pending.len();
                self.clip.finish(offer, pending, moved_all);
            } else if out.uncertain > 0 || !unique(items) {
                // Copies and links borrow even a partial cut. Keep that
                // exact offer unless the source or the commit is unsafe.
                revoke();
            }
        }
        if out.changed() {
            self.remember(history);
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
        assert!(crate::check::isolated() && !self.live && self.substitute.borrow().is_some());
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
            || !crate::check::isolated()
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
            let ui = Progress::new(Some(owner), check);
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
