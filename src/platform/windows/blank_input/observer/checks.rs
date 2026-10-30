use super::*;
pub(in crate::platform::windows::blank_input) fn probe(controller: HWND) -> AppResult<bool> {
    let host = super::super::super::desktop::find_host().ok_or("检查时桌面宿主暂不可用")?;
    for _ in 0..6 {
        let observer = Observer::start(controller, host.icons)?;
        let shared = observer.shared.clone();
        if shared.thread.load(Ordering::Acquire) == 0 || observer.take().is_some() {
            return Err("手势监听初始化状态错误".into());
        }
        drop(observer);
        super::super::checks::wait(|| Ok(shared.thread.load(Ordering::Acquire) == 0))?;
        if !shared.stopped.load(Ordering::Acquire) {
            return Err("手势监听没有停止".into());
        }
    }
    Ok(true)
}
