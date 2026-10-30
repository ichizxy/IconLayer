//! Drive the real request/result path with synthetic pixels, never Shell files.
use super::*;
use crate::{
    application::ports::{IconImage, ShellAccess},
    domain::catalog::{Availability, Item, ItemKind},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

struct SyntheticShell(Arc<AtomicUsize>);
impl ShellAccess for SyntheticShell {
    fn icon(&mut self, _: &ItemTarget, size: u32) -> AppResult<IconImage> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(image(size))
    }
    fn open(&mut self, _: &ItemTarget) -> AppResult<()> {
        Err("图标检查禁止打开文件".into())
    }
}
fn image(size: u32) -> IconImage {
    IconImage {
        size,
        pixels: vec![0xff112233; (size * size) as usize],
    }
}
fn finish_requests(state: &mut State) -> AppResult<()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !state.pending_icons.is_empty() {
        for event in state.shell.as_ref().unwrap().drain() {
            state.apply_shell_event(event);
        }
        if Instant::now() > deadline {
            return Err("合成图标工作线程未完成".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}
pub(super) fn run() -> AppResult<()> {
    let pool = IconCachePool::new(32 * 32 * 4); // Deliberately only one icon fits.
    let mut app = BoxSession::preview("图标预算检查".into());
    app.icons = pool.session();
    app.items = (0..6)
        .map(|i| Item {
            target: ItemTarget::FileSystem(PathBuf::from(format!("synthetic-{i}"))),
            name: format!("合成项目 {i}"),
            kind: ItemKind::File,
            availability: Availability::Available,
            metadata: Default::default(),
        })
        .collect();
    let calls = Arc::new(AtomicUsize::new(0));
    let worker_calls = calls.clone();
    let mut state = State::new(app, null_mut(), Config::default(), false);
    state.shell = Some(Rc::new(ShellWorker::start(
        move || Ok(Box::new(SyntheticShell(worker_calls))),
        || {},
    )?));
    state.request_visible_icons();
    let expected = state.pending_icons.len();
    if expected < 2 {
        return Err("预算检查需要至少两个可见项目".into());
    }
    finish_requests(&mut state)?;
    let mut pressure = pool.session();
    pressure.insert(ItemTarget::FileSystem("pressure".into()), image(32));
    if !state.app.icons.is_empty() {
        return Err("没有触发跨盒子淘汰".into());
    }
    for _ in 0..100 {
        state.request_visible_icons();
    }
    if !state.pending_icons.is_empty() || calls.load(Ordering::SeqCst) != expected {
        return Err("图标淘汰导致静止视口重新请求".into());
    }
    state.app.layout.collapsed = true;
    state.request_visible_icons();
    state.app.layout.collapsed = false;
    state.request_visible_icons();
    if state.pending_icons.len() != expected {
        return Err("展开后没有重新请求可见图标".into());
    }
    finish_requests(&mut state)?;
    let previous_generation = state.icon_generation;
    state.invalidate_icons();
    state.apply_shell_event(ShellEvent::Icon {
        request: IconRequest {
            owner: state.owner,
            target: state.app.items[0].target.clone(),
            generation: previous_generation,
            size: 32,
        },
        result: Ok(image(32)),
    });
    if !state.app.icons.is_empty() {
        return Err("旧代次图标进入了新缓存".into());
    }
    drop(state);
    drop(pressure);
    if pool.allocated_bytes() != 0 {
        return Err("窗口销毁后图标预算未释放".into());
    }
    println!(
        "{}",
        serde_json::json!({
            "icon_budget_runtime":"passed", "synthetic_only":true,
            "initial_requests":expected,"repeated_stationary_requests":0,
            "collapse_retry":true,"stale_generation_rejected":true,"bytes_after_drop":0,
        })
    );
    Ok(())
}
