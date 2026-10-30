use super::scope;
use crate::{
    application::AppResult, domain::desktop_gesture::*,
    platform::windows::notification::UiNotification,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ptr::null_mut,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
mod checks;
mod input;
pub(super) use checks::probe;
use input::mouse;
#[derive(Clone, Copy)]
pub(in crate::platform::windows) struct Gesture {
    pub context: bool,
    hidden: bool,
    pub pair: Pair,
    pub windows: [usize; 4],
    pub icons: usize,
    pub explorer: u32,
    activity: u64,
}
struct Shared {
    stopped: AtomicBool,
    revision: AtomicU64,
    activity: AtomicU64,
    pending: Mutex<Option<Gesture>>,
    thread: AtomicU32,
    icons: usize,
    hidden: AtomicBool,
    context_held: AtomicBool,
    scope: Mutex<Arc<scope::HiddenScope>>,
}
struct Route {
    shared: Arc<Shared>,
    detector: DoubleClick,
    context: ContextClick,
    context_leaf: Option<usize>,
    hidden: bool,
    windows: VecDeque<(Point, usize)>,
    surface: Option<Surface>,
    notify: Box<dyn Fn() + Send>,
}
// Hook APIs have no user data. This private thread alone owns its routing slot;
// it is cleared after unhooking, before that thread exits.
thread_local! {static ROUTE:RefCell<Option<Route>>=const{RefCell::new(None)};}
pub(in crate::platform::windows) struct Observer {
    shared: Arc<Shared>,
    target: Option<UiNotification>,
    worker: Option<JoinHandle<()>>,
}
impl Observer {
    pub fn start(controller: HWND, icons: HWND) -> AppResult<Self> {
        let mut explorer = 0;
        unsafe {
            GetWindowThreadProcessId(icons, &mut explorer);
        }
        if explorer == 0 {
            return Err("桌面图标宿主已经失效".into());
        }
        let target = UiNotification::new(controller, super::GESTURE);
        let notify = target.notifier();
        let shared = Arc::new(Shared {
            stopped: AtomicBool::new(false),
            revision: AtomicU64::new(0),
            activity: AtomicU64::new(0),
            pending: Mutex::new(None),
            thread: AtomicU32::new(0),
            icons: icons as usize,
            hidden: AtomicBool::new(false),
            context_held: AtomicBool::new(false),
            scope: Mutex::new(Arc::new(scope::HiddenScope::default())),
        });
        let state = shared.clone();
        let (send, ready) = mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("desktop-blank-input".into())
            .spawn(move || unsafe {
                let mut msg: MSG = std::mem::zeroed();
                if windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
                    windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                )
                .is_null()
                {
                    let _ = send.send(Err(std::io::Error::last_os_error().to_string()));
                    return;
                }
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                state.thread.store(GetCurrentThreadId(), Ordering::Release);
                ROUTE.with(|r| {
                    *r.borrow_mut() = Some(Route {
                        shared: state.clone(),
                        detector: Default::default(),
                        context: Default::default(),
                        context_leaf: None,
                        hidden: false,
                        windows: VecDeque::with_capacity(4),
                        surface: None,
                        notify: Box::new(notify),
                    })
                });
                let mouse = SetWindowsHookExW(
                    WH_MOUSE_LL,
                    Some(mouse),
                    GetModuleHandleW(std::ptr::null()),
                    0,
                );
                let mouse_error = mouse.is_null().then(std::io::Error::last_os_error);
                let event = SetWinEventHook(
                    EVENT_OBJECT_CREATE,
                    EVENT_OBJECT_NAMECHANGE,
                    null_mut(),
                    Some(changed),
                    explorer,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                let valid = !mouse.is_null() && !event.is_null();
                let _ = send.send(if valid {
                    Ok(())
                } else {
                    Err(mouse_error
                        .unwrap_or_else(std::io::Error::last_os_error)
                        .to_string())
                });
                if valid {
                    while !state.stopped.load(Ordering::Acquire)
                        && GetMessageW(&mut msg, null_mut(), 0, 0) > 0
                    {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                if !mouse.is_null() {
                    UnhookWindowsHookEx(mouse);
                }
                if !event.is_null() {
                    UnhookWinEvent(event);
                }
                ROUTE.with(|r| r.borrow_mut().take());
                state.thread.store(0, Ordering::Release);
            })?;
        let owner = Self {
            shared,
            target: Some(target),
            worker: Some(worker),
        };
        ready
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "桌面手势监听启动超时")??;
        Ok(owner)
    }
    pub fn take(&self) -> Option<Gesture> {
        self.shared.pending.lock().ok()?.take()
    }
    pub(super) fn mode(&self, hidden: bool, scope: Arc<scope::HiddenScope>) {
        if let Ok(mut saved) = self.shared.scope.lock() {
            *saved = scope;
        }
        self.shared.hidden.store(hidden, Ordering::Release);
    }
    pub fn revision(&self) -> u64 {
        self.shared.revision.load(Ordering::Acquire)
    }
    pub fn context_held(&self) -> bool {
        self.shared.context_held.load(Ordering::Acquire)
    }
    pub fn current(&self, gesture: &Gesture) -> bool {
        !self.shared.stopped.load(Ordering::Acquire)
            && self.shared.hidden.load(Ordering::Acquire) == gesture.hidden
            && self.revision() == gesture.pair.surface.revision
            && self.shared.activity.load(Ordering::Acquire) == gesture.activity
    }
}
impl Drop for Observer {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        self.target = None;
        let thread = self.shared.thread.load(Ordering::Acquire);
        if thread != 0 {
            unsafe {
                PostThreadMessageW(thread, WM_QUIT, 0, 0);
            }
        }
        if let Some(worker) = self.worker.take() {
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}
unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if !matches!(
        event,
        EVENT_OBJECT_CREATE
            | EVENT_OBJECT_DESTROY
            | EVENT_OBJECT_SHOW
            | EVENT_OBJECT_HIDE
            | EVENT_OBJECT_REORDER
            | EVENT_OBJECT_LOCATIONCHANGE
            | EVENT_OBJECT_NAMECHANGE
    ) {
        return;
    }
    ROUTE.with(|r| {
        if let Ok(mut route) = r.try_borrow_mut() {
            if let Some(route) = route.as_mut() {
                if window as usize == route.shared.icons {
                    route.shared.revision.fetch_add(1, Ordering::AcqRel);
                    route.detector.reset();
                    route.context.cancel();
                    route.windows.clear();
                }
            }
        }
    });
}
