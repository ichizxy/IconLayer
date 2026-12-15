//! One expectation around an ordinary preview right-click. Only this STA's
//! own test may arm it. The production path supplies every observed value.
use super::*;
use crate::menu::Action as Model;

mod tracker;

#[derive(Clone, Copy)]
pub(crate) struct Plan {
    pub mode: Mode,
    pub native: bool,
    pub source: &'static str,
    pub action: Option<Model>,
    pub before: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct View {
    pub host: HWND,
    pub child: HWND,
    pub refresh: bool,
    pub name: bool,
    pub kind: bool,
}

pub(crate) fn tag(action: Model) -> Option<&'static str> {
    match action {
        Model::Refresh => Some("refresh"),
        Model::ByName => Some("name"),
        Model::ByType => Some("type"),
        Model::Layout(crate::model::LayoutAction::Visible) => Some("visible"),
        Model::Open
        | Model::Properties
        | Model::CancelCut
        | Model::New(_)
        | Model::File(_)
        | Model::Layout(_)
        | Model::Settings
        | Model::Shelf(_)
        | Model::CustomizeIcon => None,
    }
}

struct Trial {
    owner: HWND,
    plan: Plan,
    tracker: tracker::Tracker,
    observed: Cell<Option<View>>,
    bindings: Cell<u8>,
    injected: Cell<bool>,
    permitted: Cell<bool>,
    commit: Cell<Option<(Model, usize)>>,
    recorded: Cell<bool>,
    failed: Cell<bool>,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Trial>>> = const { RefCell::new(None) };
    static NEW_ROWS: Cell<Option<i32>> = const { Cell::new(None) };
}

// V4 can report a missing "New" as an observation. This integration check
// specifically requires the verified, expanded child, not its placeholder.
pub(crate) fn new_submenu(menu: HMENU) -> AppResult<()> {
    if let Some(previous) = NEW_ROWS.get() {
        let n = unsafe { GetMenuItemCount(Some(menu)) };
        if previous != 0 || n <= 1 {
            return Err("新建子菜单重复或未物化".into());
        }
        NEW_ROWS.set(Some(n));
    }
    Ok(())
}

pub(crate) fn dynamic(
    owner: HWND,
    dir: &Path,
    right: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    if !crate::check::isolated() || !tracker::preview(owner) || active() || NEW_ROWS.get().is_some()
    {
        return Err("需要独占的隔离预览".into());
    }
    NEW_ROWS.set(Some(0));
    let result = cancelled(Mode::Native, &[], false, || {
        exercise(
            owner,
            dir,
            "new-live",
            Action::View { new_items: true },
            right,
        )
    });
    let rows = NEW_ROWS.take().unwrap_or_default();
    result?;
    if rows <= 1 || !windows().is_empty() {
        return Err("没有完整观察到真实新建子级和取消".into());
    }
    println!(r#"{{"integration":"dynamic","new_rows":{rows},"commands":0}}"#);
    Ok(())
}

fn current() -> Option<Rc<Trial>> {
    CURRENT.with_borrow(Clone::clone)
}

pub(crate) fn active() -> bool {
    CURRENT.with_borrow(Option::is_some)
}

pub(crate) fn drive(
    owner: HWND,
    plan: Plan,
    trigger: impl FnOnce() -> AppResult<()>,
) -> AppResult<Option<View>> {
    if !crate::check::isolated()
        || active()
        || CHECK.with_borrow(Option::is_some)
        || !tracker::preview(owner)
        || plan.action.is_some_and(|a| tag(a).is_none())
        || !matches!(plan.mode, Mode::Native | Mode::Builtin | Mode::Custom)
        || !matches!(
            plan.source,
            "folder_background" | "view_background" | "selection"
        )
        || (plan.source == "selection" && plan.action.is_some())
    {
        return Err("集成检查要求独立的本线程预览和已知应用操作".into());
    }
    let run = Rc::new(Trial {
        owner,
        plan,
        tracker: tracker::Tracker::default(),
        observed: Cell::new(None),
        bindings: Cell::new(0),
        injected: Cell::new(false),
        permitted: Cell::new(false),
        commit: Cell::new(None),
        recorded: Cell::new(false),
        failed: Cell::new(false),
    });
    CURRENT.set(Some(run.clone()));
    let result = trigger();
    CURRENT.take();
    run.tracker.stop(owner)?;
    result?;
    let seen = run.observed.get();
    // Explicit navigation tears down the projection and queries a fresh
    // HMENU from the *same* cached view. Other paths bind exactly once.
    let expected_bindings = if plan.source == "view_background" {
        1 + u8::from(plan.native && plan.mode != Mode::Native)
    } else {
        0
    };
    if run.failed.get()
        || !run.recorded.get()
        || run.bindings.get() != expected_bindings
        || seen.is_some() != (plan.source == "view_background")
        || run.injected.get() != (plan.source == "folder_background")
        || run.tracker.finished() != plan.native
        || run.permitted.get() != plan.action.is_some()
        || run.commit.get() != plan.action.map(|a| (a, plan.before))
        || !tracker::preview(owner)
        || !windows().is_empty()
    {
        return Err("缺少唯一的集成菜单、来源、模型或操作回执".into());
    }
    let action = plan.action.and_then(tag).unwrap_or("none");
    println!(
        r#"{{"integration":"receipt","mode":"{}","system":{},"source":"{}","injected":{},"action":"{action}","commits":{},"items_before":{}}}"#,
        plan.mode.name(),
        plan.native,
        plan.source,
        run.injected.get(),
        u8::from(run.commit.get().is_some()),
        plan.before
    );
    Ok(seen)
}

pub(crate) fn fail_view(owner: HWND) -> bool {
    current().is_some_and(|r| {
        r.owner == owner && r.plan.source == "folder_background" && !r.injected.replace(true)
    })
}

pub(crate) fn view(owner: HWND, host: HWND, child: HWND, refresh: bool, name: bool, kind: bool) {
    if let Some(r) = current() {
        let sample = View {
            host,
            child,
            refresh,
            name,
            kind,
        };
        r.bindings.set(r.bindings.get().saturating_add(1));
        if owner != r.owner
            || r.observed
                .replace(Some(sample))
                .is_some_and(|prior| prior != sample)
        {
            r.failed.set(true);
        }
    }
}

pub(crate) fn begin(owner: HWND, root: HMENU, actions: &[(u32, Model)]) -> AppResult<()> {
    if let Some(r) = current() {
        if r.owner != owner || !r.plan.native || r.failed.get() {
            return Err("集成检查拒绝意外原生菜单".into());
        }
        r.tracker.begin(owner, root, r.plan.action, actions)?;
    }
    Ok(())
}

pub(crate) fn selected(owner: HWND, w: WPARAM, l: LPARAM) {
    if let Some(r) = current().filter(|r| r.owner == owner) {
        r.tracker.selected(w, l);
    }
}

pub(crate) fn end(owner: HWND, id: u32) -> AppResult<()> {
    if let Some(r) = current() {
        if r.owner != owner || !r.plan.native {
            return Err("检查收到意外原生菜单结果".into());
        }
        r.tracker.end(owner, id)?;
    }
    Ok(())
}

pub(crate) fn permit(action: Model) -> bool {
    current().is_some_and(|r| {
        !r.failed.get()
            && r.plan.action == Some(action)
            && tag(action).is_some()
            && r.observed.get().is_some() == (r.plan.source == "view_background")
            && r.injected.get() == (r.plan.source == "folder_background")
            && r.tracker.finished() == r.plan.native
            && !r.permitted.replace(true)
    })
}

pub(crate) fn commit(action: Model, displayed_items: usize) {
    if let Some(r) = current()
        && (!r.permitted.get() || r.commit.replace(Some((action, displayed_items))).is_some())
    {
        r.failed.set(true);
    }
}

pub(in crate::menu) fn record(req: &Request<'_>, report: &Report, ok: bool) {
    if let Some(r) = current() {
        let p = r.plan;
        let source_reason = if r.injected.get() {
            "injected_view_failure"
        } else {
            "none"
        };
        let reason = if p.native && p.mode != Mode::Native {
            "explicit_system"
        } else {
            "none"
        };
        if r.recorded.replace(true)
            || !ok
            || req.owner != r.owner
            || req.mode != p.mode
            || report.provider
                != if p.native {
                    "system_classic"
                } else {
                    p.mode.name()
                }
            || report.reason != reason
            || report.source != p.source
            || report.fallback != r.injected.get()
            || report.source_reason != source_reason
            || report.command != p.action.and_then(tag).unwrap_or("none")
            || report.count != u8::from(p.action.is_some())
        {
            r.failed.set(true);
        }
    }
}
