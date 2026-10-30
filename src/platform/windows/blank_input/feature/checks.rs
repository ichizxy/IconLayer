//! Uses the actual asynchronous feature with an isolated parent and fake port.
use super::*;
use std::sync::Condvar;
#[derive(Default)]
struct State {
    shown: bool,
    block: bool,
    started: bool,
    fail_hide: bool,
    fail_restore: bool,
    captures: usize,
    replacements: Vec<bool>,
}
type Shared = Arc<(Mutex<State>, Condvar)>;
struct Icons {
    shared: Shared,
    original: Option<bool>,
    healthy: bool,
}
impl DesktopIcons for Icons {
    fn healthy(&self) -> bool {
        self.healthy
    }
    fn visible(&self) -> AppResult<bool> {
        Ok(self.shared.0.lock().unwrap().shown)
    }
    fn hide(&mut self, original: bool) -> AppResult<()> {
        self.original = Some(original);
        let (state, changed) = &*self.shared;
        let mut s = state.lock().unwrap();
        s.started = true;
        changed.notify_all();
        while s.block {
            s = changed.wait(s).unwrap();
        }
        s.shown = false;
        if std::mem::take(&mut s.fail_hide) {
            return Err("simulated partial hide failure".into());
        }
        Ok(())
    }
    fn restore(&mut self, original: bool) -> AppResult<()> {
        let mut s = self.shared.0.lock().unwrap();
        if std::mem::take(&mut s.fail_restore) {
            self.healthy = false;
            return Err("simulated disconnected bridge".into());
        }
        s.shown = original;
        self.original = None;
        Ok(())
    }
}
impl Drop for Icons {
    fn drop(&mut self) {
        if let Some(original) = self.original {
            self.shared.0.lock().unwrap().shown = original;
        }
    }
}
fn fixture(original: bool, controller: HWND) -> (Feature, Shared) {
    let shared = Arc::new((
        Mutex::new(State {
            shown: original,
            ..Default::default()
        }),
        Condvar::new(),
    ));
    let state = shared.clone();
    let mut feature = Feature::with_icons(Arc::new(move |original| {
        {
            let mut s = state.0.lock().unwrap();
            if let Some(original) = original {
                s.replacements.push(original);
            } else {
                s.captures += 1;
            }
        }
        Ok(Box::new(Icons {
            shared: state.clone(),
            original,
            healthy: true,
        }))
    }));
    feature.bind(controller);
    (feature, shared)
}
fn hide(feature: &mut Feature, controller: HWND, parent: HWND) -> AppResult<()> {
    feature.hide_with(restore_surface::Surfaces::create_at(controller, parent)?)
}
fn settle(feature: &mut Feature, controller: HWND) -> AppResult<()> {
    super::super::checks::wait(|| {
        feature.completed(false, controller)?;
        Ok(feature.work.is_none())
    })
}
fn require(condition: bool, error: &str) -> AppResult<()> {
    if !condition {
        return Err(error.into());
    }
    Ok(())
}
pub(in crate::platform::windows::blank_input) fn probe(
    controller: HWND,
    parent: HWND,
) -> AppResult<bool> {
    for original in [false, true] {
        let (mut feature, shared) = fixture(original, controller);
        for mode in 0..3 {
            hide(&mut feature, controller, parent)?;
            settle(&mut feature, controller)?;
            require(
                feature.phase() == Phase::Hidden(original) && !shared.0.lock().unwrap().shown,
                "模拟隐藏没有保留原状态",
            )?;
            match mode {
                0 => feature.show()?,
                1 => feature.disable()?,
                _ => feature.host_changed()?,
            }
            settle(&mut feature, controller)?;
            require(
                feature.phase() == Phase::Visible
                    && feature.surfaces.is_none()
                    && shared.0.lock().unwrap().shown == original,
                "模拟恢复/停用/宿主恢复失败",
            )?;
        }
        // A partial hide failure still drops its armed guard and restores.
        shared.0.lock().unwrap().fail_hide = true;
        hide(&mut feature, controller, parent)?;
        require(
            settle(&mut feature, controller).is_err(),
            "没有报告模拟隐藏失败",
        )?;
        require(
            feature.phase() == Phase::Visible && shared.0.lock().unwrap().shown == original,
            "失败的隐藏遗留了图标状态",
        )?;
        // Failed restore remains hidden/retryable; a new armed backend receives
        // the original value, never the currently hidden value.
        hide(&mut feature, controller, parent)?;
        settle(&mut feature, controller)?;
        shared.0.lock().unwrap().fail_restore = true;
        feature.disable_requested = false;
        feature.disable()?;
        require(
            settle(&mut feature, controller).is_err() && feature.phase() == Phase::Hidden(original),
            "失败恢复丢失了恢复义务",
        )?;
        feature.disable()?;
        require(
            feature.work.is_none() && feature.phase() == Phase::Hidden(original),
            "恢复失败后停用触发了自动轮询重试",
        )?;
        feature.show()?;
        settle(&mut feature, controller)?;
        let replaced = {
            let s = shared.0.lock().unwrap();
            s.replacements == [original] && s.shown == original
        };
        require(replaced, "重建恢复连接捕获了错误状态")?;
        hide(&mut feature, controller, parent)?;
        settle(&mut feature, controller)?;
        drop(feature);
        require(
            shared.0.lock().unwrap().shown == original,
            "正常退出没有恢复原状态",
        )?;
        // An immediate show during a slow hide must keep a single interval.
        let (mut feature, shared) = fixture(original, controller);
        shared.0.lock().unwrap().block = true;
        hide(&mut feature, controller, parent)?;
        super::super::checks::wait(|| Ok(shared.0.lock().unwrap().started))?;
        feature.show()?;
        feature.hide(controller)?; // Must return before trying a real parent.
        require(
            matches!(feature.phase(), Phase::Hiding(_)),
            "取消隐藏过早释放了恢复区间",
        )?;
        {
            shared.0.lock().unwrap().block = false;
            shared.1.notify_all();
        }
        settle(&mut feature, controller)?;
        let restored_once = {
            let s = shared.0.lock().unwrap();
            s.shown == original && s.captures == 1
        };
        require(
            feature.phase() == Phase::Visible && feature.surfaces.is_none() && restored_once,
            "快速恢复出现并行隐藏或残留",
        )?;
        // Exiting while a worker is finishing must harvest and restore too.
        shared.0.lock().unwrap().started = false;
        hide(&mut feature, controller, parent)?;
        drop(feature);
        require(
            shared.0.lock().unwrap().shown == original,
            "后台隐藏期间退出未恢复",
        )?;
    }
    Ok(true)
}
