//! A separate one-shot supervisor owns the authorization and monitors
//! liveness. The owner has no ordinary interactive entry point, and the
//! existing recovery guard is already live when the supervisor grants cutover.
pub(crate) mod dnd;
mod private;
mod review;
mod samples;
mod supervisor;
pub(crate) mod tray;
mod witness;
use witness::Witness;

use super::*;
use crate::{
    check, shell,
    window::{self, Window},
};
use guard::Kernel;
use samples::Samples;
use std::{
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    Win32::System::{StationsAndDesktops::*, Threading::*},
    core::HSTRING,
};

pub(crate) use private::{check, peer};

const LAUNCH: &str = "RUST_ICON_LAYER_TRIAL_ONCE";
const WATCHER: PCWSTR = w!("RustIconLayer.Trial.Supervisor.v1");
const SURFACE: PCWSTR = w!("RustIconLayer.Trial.Surface.v1");
const GUARD: PCWSTR = w!("RustIconLayer.Trial.Guard.v1");
const START: Duration = Duration::from_secs(8);
const DURATION: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(15);

pub(crate) fn tick() -> u64 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Review,
    Desktop,
    Preview,
    Private,
    PrivatePreview,
    NoGrant,
    Deadline,
    Crash,
    Stalled,
    Interrupted,
    Emergency,
    Obscured,
    Lost,
    Dual,
    Paused,
}

impl Case {
    fn name(self) -> &'static str {
        match self {
            Self::Review => "test-desktop",
            Self::Desktop => "desktop",
            Self::Preview => "preview",
            Self::Private => "controlled_escape",
            Self::PrivatePreview => "preview_timer",
            Self::NoGrant => "no_grant",
            Self::Deadline => "timer",
            Self::Crash => "abrupt_exit",
            Self::Stalled => "stalled_loop",
            Self::Interrupted => "startup_exit",
            Self::Emergency => "bound_emergency",
            Self::Obscured => "obscured_active",
            Self::Lost => "watcher_exit",
            Self::Dual => "watcher_owner_exit",
            Self::Paused => "watcher_paused",
        }
    }
    fn private(self) -> bool {
        !matches!(self, Self::Review | Self::Desktop | Self::Preview)
    }
    fn layered(self) -> bool {
        !matches!(self, Self::Preview | Self::PrivatePreview)
    }
    fn scope(self, watcher: u32) -> Scope {
        if matches!(self, Self::Review | Self::Desktop) {
            Scope::Desktop
        } else if matches!(self, Self::Lost | Self::Dual) {
            Scope::Mounted(private::fixture_pid().unwrap_or(0))
        } else {
            Scope::Mounted(watcher)
        }
    }
    fn limit(self) -> Option<Duration> {
        match self {
            Self::Review => None,
            Self::PrivatePreview | Self::Stalled => Some(Duration::from_millis(1200)),
            _ => Some(DURATION),
        }
    }
    fn mailbox_class(self) -> PCWSTR {
        if self == Self::Review {
            review::CLASS
        } else {
            supervisor::CLASS
        }
    }
    fn samples(self, token: &str, create: bool) -> AppResult<Option<Samples>> {
        if self.private() != check::isolated() {
            return Err("试验来源与授权域不符".into());
        }
        (self != Self::Review)
            .then(|| Samples::bind(token, create))
            .transpose()
    }
}

// The watcher, owner and all synthetic host threads must agree. No fallback
// from an absent private fixture to Desktop, or from a locked session to real.
fn desktop_matches(private: bool) -> AppResult<()> {
    let d = unsafe { GetThreadDesktop(GetCurrentThreadId()) }.map_err(error)?;
    let mut active = 2u32;
    unsafe {
        GetUserObjectInformationW(
            HANDLE(d.0),
            UOI_IO,
            Some((&raw mut active).cast()),
            size_of_val(&active) as u32,
            None,
        )
    }
    .map_err(error)?;
    if active != u32::from(!private) {
        return Err("试验桌面与授权环境不符".into());
    }
    Ok(())
}

fn initial(scope: Scope) -> AppResult<Host> {
    initial_with(scope, |_, _| {})
}

fn initial_with(scope: Scope, rejected: impl FnOnce(Host, NativeStatus)) -> AppResult<Host> {
    let host = Host::find(scope)?;
    let status = native_status(host);
    if status != NativeStatus::Ready {
        rejected(host, status);
        return Err("原层被占用、遮断或输入未释放".into());
    }
    Ok(host)
}

fn responsive(host: Host) -> bool {
    input_status(host) == NativeStatus::Ready
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeStatus {
    Ready,
    Unconfirmed,
    LayerPresent,
    Interlocked,
    Capture,
    Menu,
    NoQueue,
    Hung,
}

fn input_status(host: Host) -> NativeStatus {
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let thread = GetWindowThreadProcessId(host.native, None);
        if thread == 0 || GetGUIThreadInfo(thread, &mut gui).is_err() {
            NativeStatus::NoQueue
        } else if !gui.hwndCapture.is_invalid() {
            NativeStatus::Capture
        } else if !gui.hwndMenuOwner.is_invalid() {
            NativeStatus::Menu
        } else if [host.root, host.view, host.native]
            .into_iter()
            .any(|h| IsHungAppWindow(h).as_bool())
        {
            NativeStatus::Hung
        } else {
            NativeStatus::Ready
        }
    }
}

fn native_status(host: Host) -> NativeStatus {
    if !host.confirmed() {
        NativeStatus::Unconfirmed
    } else if find_child(host.view, host.scope.layer()).is_some() {
        NativeStatus::LayerPresent
    } else if !Kernel::idle(host.scope) {
        NativeStatus::Interlocked
    } else {
        input_status(host)
    }
}

// A successful restore can return control to Explorer mid-gesture. Wait
// only on its input queue, never cancel another window's capture or menu.
// Recheck the original binding and interlock on every sample.
fn settle_input(
    mut read: impl FnMut() -> NativeStatus,
    timeout: Duration,
) -> (NativeStatus, NativeStatus) {
    let start = Instant::now();
    let first = read();
    let mut status = first;
    while matches!(
        status,
        NativeStatus::Capture | NativeStatus::Menu | NativeStatus::NoQueue
    ) && start.elapsed() < timeout
    {
        sleep(POLL);
        status = read();
    }
    (first, status)
}

fn host_seal(h: Host) -> String {
    format!(
        "host.{}.{:x}.{:x}.{:x}",
        h.process, h.root.0 as usize, h.view.0 as usize, h.native.0 as usize
    )
}

fn host_observation(host: Host, phase: &str, timeout: Duration) -> AppResult<()> {
    let root = if is_class(host.root, w!("Progman")) {
        "Progman"
    } else if is_class(host.root, w!("WorkerW")) {
        "WorkerW"
    } else {
        "PrivateRoot"
    };
    let layout = crate::screens::Layout::physical()?;
    let screens = layout.monitors.len();
    let hit = layout
        .monitors
        .iter()
        .filter(|m| {
            let r = m.work;
            let p = POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            (unsafe { WindowFromPoint(p) }) == host.native
        })
        .count();
    let (first, last) = settle_input(|| native_status(host), timeout);
    let ok = last == NativeStatus::Ready;
    println!(
        r#"{{"trial":"{phase}","root":"{root}","native_available":{ok},"native_first":"{first:?}","native_final":"{last:?}","monitors":{screens},"native_center_hits":{hit},"other_or_occluded":{}}}"#,
        screens - hit
    );
    if !ok {
        return Err("无法确认原宿主及输入状态".into());
    }
    Ok(())
}

// Snapshot after rejection, never an alternate authorization check. Report only
// fixed reason codes: no window handles, property values or desktop contents.
fn preflight_rejected(host: Host, status: NativeStatus) {
    let mut reasons = Vec::new();
    if status == NativeStatus::Unconfirmed || status == NativeStatus::LayerPresent {
        let mut flag = |failed, reason: &'static str| {
            if failed && !reasons.contains(&reason) {
                reasons.push(reason);
            }
        };
        let scope = host.scope;
        flag(!host.valid(), "host_changed");
        flag(marker(host.native, scope) != 0, "native_marker");
        flag(!host.cutover_mark().is_invalid(), "cutover_marker");
        match host.image_owner() {
            None => flag(true, "image_key_unavailable"),
            Some(owner) => flag(owner != 0, "image_marker"),
        }
        flag(
            !unsafe { GetPropW(host.native, scope.old_tag()) }.is_invalid(),
            "legacy_marker",
        );
        flag(unsafe { IsIconic(host.root) }.as_bool(), "root_minimized");
        for (window, disabled, hidden, uncovered) in [
            (host.root, "root_disabled", "root_hidden", "root_coverage"),
            (host.view, "view_disabled", "view_hidden", "view_coverage"),
            (
                host.native,
                "native_disabled",
                "native_hidden",
                "native_coverage",
            ),
        ] {
            flag(!unsafe { IsWindowEnabled(window) }.as_bool(), disabled);
            flag(!unsafe { IsWindowVisible(window) }.as_bool(), hidden);
            flag(!covers_work([window]), uncovered);
        }
        flag(!visible(host.native), "native_style_hidden");
        let mut previous = None;
        while let Ok(child) =
            unsafe { FindWindowExW(Some(host.view), previous, scope.layer(), None) }
        {
            flag(true, "layer_present");
            flag(visible(child), "layer_visible");
            flag(marker(child, scope) != 0, "layer_marker");
            flag(!Binding::input_released(child), "layer_input_unreleased");
            previous = Some(child);
        }
    }
    println!(
        r#"{{"trial":"preflight","native_status":"{status:?}","observed_flags":{reasons:?}}}"#
    );
}

pub(crate) fn preflight() -> AppResult<()> {
    let result = (|| {
        desktop_matches(false)?;
        let _pin = samples::executable()?;
        let host = initial_with(Scope::Desktop, preflight_rejected)?;
        host_observation(host, "preflight", Duration::ZERO)?;
        Witness::plan(host)?.log("preflight", host.native)
    })();
    report("preflight", result)
}

pub(crate) fn run(layered: bool) -> AppResult<()> {
    let case = if layered {
        Case::Desktop
    } else {
        Case::Preview
    };
    report(case.name(), supervisor::run(case))
}

pub(crate) fn review() -> AppResult<()> {
    report(Case::Review.name(), supervisor::run(Case::Review))
}

fn report(case: &str, result: AppResult<()>) -> AppResult<()> {
    let status = match &result {
        Ok(()) => "pass",
        Err(e) if e == witness::BLOCKED || e == review::BLOCKED => "blocked",
        Err(_) => "fail",
    };
    println!(r#"{{"trial":"{case}","status":"{status}"}}"#);
    result
}

struct Gate {
    granted: Kernel,
    prepared: Kernel,
    release: Kernel,
    active: Kernel,
    denied: Kernel,
    missed: Kernel,
}

impl Gate {
    fn open(scope: Scope, token: &str, create: bool) -> AppResult<Self> {
        let event = |name: &str| Kernel::event(scope, &format!("trial.{token}.{name}"), create);
        Ok(Self {
            granted: event("granted")?,
            prepared: event("prepared")?,
            release: event("release")?,
            active: event("active")?,
            denied: event("denied")?,
            missed: event("missed")?,
        })
    }
}

fn wait(event: &Kernel, parent: &Kernel, denied: &Kernel) -> AppResult<()> {
    let start = Instant::now();
    while !event.set() {
        if parent.set() || denied.set() || start.elapsed() > START {
            return Err("独立值守未放行".into());
        }
        sleep(POLL);
    }
    Ok(())
}

pub(crate) struct Permit {
    case: Case,
    host: Option<Host>,
    points: Option<Witness>,
    watcher: u32,
    mailbox: HWND,
    parent: Kernel,
    gate: Gate,
    samples: Option<Samples>,
}

impl Permit {
    pub(crate) fn check_shield(&self) -> bool {
        self.case == Case::Private && check::isolated()
    }
    pub(crate) fn layered(&self) -> bool {
        self.case.layered()
    }
    pub(crate) fn real_icons(&self) -> bool {
        self.case == Case::Review
    }
    pub(crate) fn items(&self) -> Vec<Item> {
        self.samples
            .as_ref()
            .map(Samples::items)
            .unwrap_or_default()
    }
    pub(crate) fn place(&mut self, state: &mut window::State) -> AppResult<()> {
        if self.real_icons() {
            let host = self.host.ok_or("真实桌面缺少宿主")?;
            let pair = review::prepare(&self.parent, host, state).inspect_err(|_| {
                let _ = self.gate.missed.signal();
            })?;
            pair.publish(self.mailbox)?;
            self.points = Some(pair);
        } else if let Some(pair) = self.points {
            state.desktop.anchor_sample(pair.icon)?;
            pair.validate(&state.desktop)?;
        }
        Ok(())
    }
    // Switching to another window during review is normal. The session
    // still checks the exact layer/host binding on every observation.
    pub(crate) fn observe(&self, hwnd: HWND) -> AppResult<()> {
        if self.real_icons() {
            return review::pulse(hwnd);
        }
        self.hits(hwnd)
    }
    fn hits(&self, hwnd: HWND) -> AppResult<()> {
        if let Some(pair) = self.points
            && let Err(reason) = pair.require(hwnd)
        {
            self.gate.missed.signal()?;
            return Err(reason);
        }
        Ok(())
    }
    pub(super) fn mark(&self, layer: HWND) -> AppResult<()> {
        if self.real_icons() {
            review::pulse(layer)?;
        }
        unsafe { SetPropW(layer, WATCHER, Some(HANDLE(self.mailbox.0))) }.map_err(error)
    }
    pub(super) fn after_hide(&self) {
        if self.case == Case::Interrupted && check::isolated() {
            std::process::exit(92);
        }
    }

    pub(crate) fn verify(&self) -> AppResult<()> {
        if self.parent.set() {
            return Err("独立值守已退出".into());
        }
        desktop_matches(self.case.private())?;
        match (&self.samples, self.real_icons()) {
            (Some(samples), false) => samples.verify(),
            (None, true) if !check::isolated() => Ok(()),
            _ => Err("试验来源与授权不符".into()),
        }
    }
    pub(super) fn check_host(&self, host: Host) -> AppResult<()> {
        if Some(host) != self.host
            || find_child(host.view, host.scope.layer()).is_some()
            || !responsive(host)
        {
            return Err("值守绑定的原宿主已变化".into());
        }
        self.verify()
    }
    pub(super) fn authorize(&self, layer: HWND, guard: Option<&Child>) -> AppResult<()> {
        self.verify()?;
        if self.gate.release.set()
            || pid(self.mailbox) != self.watcher
            || !is_class(self.mailbox, self.case.mailbox_class())
            || self.layered() && self.points.is_none()
        {
            return Err("试验放行时序无效".into());
        }
        unsafe {
            SetPropW(self.mailbox, SURFACE, Some(HANDLE(layer.0))).map_err(error)?;
            if let Some(guard) = guard {
                SetPropW(self.mailbox, GUARD, Some(HANDLE(guard.id() as _))).map_err(error)?;
            }
        }
        self.gate.prepared.signal()?;
        wait(&self.gate.release, &self.parent, &self.gate.denied)?;
        self.verify()?;
        if let Some(h) = self.host {
            if self.real_icons() {
                self.points
                    .ok_or(review::BLOCKED)?
                    .require_view(h, h.native)?;
            } else {
                self.hits(h.native)?;
            }
        }
        Ok(())
    }
}

pub(super) struct Watchdog {
    process: Kernel,
    review: Option<(HWND, HWND)>,
}

impl Watchdog {
    pub(super) fn lost(&self, elapsed: Duration) -> bool {
        self.process.set()
            || match self.review {
                Some((mailbox, layer)) => !review::alive(mailbox) || !review::alive(layer),
                None => elapsed >= DURATION + Duration::from_secs(4),
            }
    }
}

pub(super) fn watcher_process(layer: HWND) -> AppResult<Option<Watchdog>> {
    let hwnd = HWND(unsafe { GetPropW(layer, WATCHER) }.0);
    if hwnd.is_invalid() {
        return Ok(None);
    }
    let review = is_class(hwnd, review::CLASS);
    if !review && !is_class(hwnd, supervisor::CLASS) {
        return Err("独立值守窗口失效".into());
    }
    Ok(Some(Watchdog {
        process: Kernel::sibling(pid(hwnd))?,
        review: review.then_some((hwnd, layer)),
    }))
}

// No role, duration, path, PID or HWND argument. A matching live supervisor
// from this exact executable must have certified this specific child PID,
// the bound host and (for generated trials) every original sample.
fn ticket() -> AppResult<Permit> {
    let value = std::env::var(LAUNCH).map_err(|_| "缺少一次性试验授权")?;
    let mut fields = value.split(':');
    let raw = fields
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n != 0)
        .ok_or("值守窗口无效")?;
    let hwnd = HWND(raw as _);
    let name = fields.next().ok_or("试验域缺失")?;
    let case = [Case::Review, Case::Desktop, Case::Preview]
        .into_iter()
        .chain(private::CASES)
        .find(|case| case.name() == name)
        .ok_or("试验域无效")?;
    let token = fields.next().ok_or("授权标识缺失")?;
    if fields.next().is_some()
        || token.len() != 36
        || !token.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
    {
        return Err("授权标识无效".into());
    }
    desktop_matches(case.private())?;
    let watcher = pid(hwnd);
    if watcher == 0 || watcher == id() || !is_class(hwnd, case.mailbox_class()) {
        return Err("无法认证独立值守".into());
    }
    let parent = Kernel::sibling(watcher)?;
    let scope = case.scope(watcher);
    let gate = Gate::open(scope, token, false)?;
    wait(&gate.granted, &parent, &gate.denied)?;
    let certified =
        |seal: &str| unsafe { GetPropW(hwnd, &HSTRING::from(seal)).0 as usize == id() as usize };
    if !certified(&format!("{name}.{token}")) || pid(hwnd) != watcher || parent.set() {
        return Err("授权与当前试验进程不符".into());
    }
    let host = case.layered().then(|| initial(scope)).transpose()?;
    if host.is_some_and(|h| !certified(&host_seal(h))) {
        return Err("原图标层绑定不符".into());
    }
    // Only the authenticated private supervisor may share a test root.
    if case.private() {
        check::isolate();
    }
    let samples = case.samples(token, false)?;
    if let Some(files) = &samples
        && !files.seals()?.iter().all(|s| certified(s))
    {
        return Err("试验目录或样本身份不符".into());
    }
    if parent.set() {
        return Err("独立值守已退出".into());
    }
    Ok(Permit {
        case,
        watcher,
        mailbox: hwnd,
        parent,
        gate,
        host,
        points: host
            .filter(|_| samples.is_some())
            .map(|_| Witness::read(hwnd))
            .transpose()?,
        samples,
    })
}

pub(crate) fn owner() -> AppResult<()> {
    let _pin = samples::executable()?;
    let permit = ticket()?;
    let case = permit.case;
    let _com = shell::Apartment::enter()?;
    let app = Window::trial(permit)?;
    let permit = app.trial.as_ref().unwrap();
    let session = if case.layered() {
        Some(if case.private() {
            Session::attach_in(case.scope(permit.watcher), &app)?
        } else {
            Session::attach(&app)?
        })
    } else {
        permit.authorize(app.hwnd, None)?;
        reveal(app.hwnd)?;
        None
    };
    let mut tray = None;
    let result = app.run_session_with(session, || {
        permit.verify()?;
        let (at, blank) = if permit.real_icons() {
            let pair = permit.points.ok_or(review::BLOCKED)?;
            pair.validate_review(&app.state.borrow().desktop)?;
            pair.log_review("surface", permit.host.ok_or(review::BLOCKED)?, app.hwnd)?;
            pair.points()
        } else if let Some(pair) = permit.points {
            pair.validate(&app.state.borrow().desktop)?;
            pair.log("surface",app.hwnd)?;
            pair.points()
        } else {
            points(&app)?
        };
        let icon_hit = unsafe { WindowFromPoint(at) } == app.hwnd;
        let blank_hit = unsafe { WindowFromPoint(blank) } == app.hwnd;
        let attached = permit.host.is_some_and(|host| unsafe { GetParent(app.hwnd) }.ok() == Some(host.view));
        let focused = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == app.hwnd;
        let count = app.state.borrow().items.len();
        let key = if permit.real_icons() { "icons" } else { "samples" };
        println!(r#"{{"trial":"surface","tick":{},"mounted":{attached},"icon_hit":{icon_hit},"blank_hit":{blank_hit},"focused":{focused},"{key}":{count}}}"#,tick());
        let require_screen = !permit.real_icons() && (case.layered() || case.private());
        if attached != case.layered() || (require_screen && !(icon_hit && blank_hit)) {
            return Err("试验挂靠或窗口命中不符".into());
        }
        if permit.real_icons() {
            let icon = tray::Tray::new(app.hwnd, tray::Purpose::Review)?;
            icon.publish()?;
            tray = Some(icon);
        }
        permit.gate.active.signal()?;
        if case.private() {
            private::exercise(case,&app,at,blank)?;
        }
        Ok(())
    });
    drop(tray);
    let verified = permit.verify();
    drop(app);
    window::outcome(result.and(verified))
}

fn points(app: &Window) -> AppResult<(POINT, POINT)> {
    let mut origin = POINT::default();
    unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(app.hwnd, &mut origin) }
        .ok()
        .map_err(error)?;
    let state = app.state.borrow();
    let b = state.canvas.bounds;
    let icon = state.desktop.frames()[0].icon;
    let point = |x, y| POINT {
        x: x - b.left + origin.x,
        y: y - b.top + origin.y,
    };
    Ok((
        point((icon.left + icon.right) / 2, (icon.top + icon.bottom) / 2),
        point(b.right - 24, b.bottom - 24),
    ))
}
