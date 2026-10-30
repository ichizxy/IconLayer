use super::AppResult;
use std::sync::{Arc, Mutex};
struct State<T> {
    stopped: bool,
    result: Option<Result<T, String>>,
}
/// A bounded one-shot user operation. The task owns its external resources; a
/// blocked OS call cannot hold the UI, and Drop rejects its late notification.
pub struct BackgroundJob<T> {
    state: Arc<Mutex<State<T>>>,
}
impl<T: Send + 'static> BackgroundJob<T> {
    pub fn start(
        name: &str,
        task: impl FnOnce() -> Result<T, String> + Send + 'static,
        notify: impl FnOnce() + Send + 'static,
    ) -> AppResult<Self> {
        let state = Arc::new(Mutex::new(State {
            stopped: false,
            result: None,
        }));
        let shared = state.clone();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                if shared.lock().map_or(true, |s| s.stopped) {
                    return;
                }
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task))
                    .unwrap_or_else(|_| Err("后台文件任务异常，当前设置未改变".into()));
                if let Ok(mut state) = shared.lock() {
                    if state.stopped {
                        return;
                    }
                    state.result = Some(result);
                    // Caller supplies a nonblocking callback (the Windows adapter
                    // posts a message). Serialize it with Drop, before HWND teardown.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(notify));
                }
            })?;
        Ok(Self { state })
    }
    pub fn take_result(&self) -> Option<Result<T, String>> {
        self.state.lock().ok()?.result.take()
    }
}
impl<T> Drop for BackgroundJob<T> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.stopped = true;
            state.result = None;
        }
    }
}
