//! Orchestrates bounded asynchronous validation and guarded icon transitions.
use super::*;
use crate::{
    application::{
        AppResult,
        background_job::BackgroundJob,
        desktop_toggle::{DesktopToggle, Phase},
        ports::DesktopIcons,
    },
    platform::windows::{icon_guard::GuardedIcons, notification::UiNotification},
};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::HWND;
mod checks;
mod teardown;
pub(super) use checks::probe;
type Icons = Arc<Mutex<Box<dyn DesktopIcons + Send>>>;
pub(in crate::platform::windows) type IconFactory =
    Arc<dyn Fn(Option<bool>) -> AppResult<Box<dyn DesktopIcons + Send>> + Send + Sync>;
enum Work {
    Hidden(Icons, bool, Arc<scope::HiddenScope>),
    Shown,
}
enum Operation {
    Hide(u64),
    Show(u64),
}
pub(in crate::platform::windows) struct Feature {
    factory: IconFactory,
    scope: Arc<scope::HiddenScope>,
    menu: Option<crate::domain::desktop_gesture::Point>,
    state: DesktopToggle,
    observer: Option<Observer>,
    failed_registration: bool,
    validation: Option<(Gesture, BackgroundJob<bool>)>,
    work: Option<(Operation, BackgroundJob<Work>)>,
    restore_after_hide: bool,
    disable_requested: bool,
    icons: Option<Icons>,
    surfaces: Option<restore_surface::Surfaces>,
    target: Option<UiNotification>,
    reader: super::super::native_desktop::regions::Reader,
}
impl Default for Feature {
    fn default() -> Self {
        Self::with_icons(Arc::new(|original| {
            Ok(Box::new(if let Some(original) = original {
                GuardedIcons::start_restore(original)?
            } else {
                GuardedIcons::start()?
            }))
        }))
    }
}
impl Feature {
    pub fn with_icons(factory: IconFactory) -> Self {
        Self {
            factory,
            scope: Default::default(),
            menu: None,
            state: Default::default(),
            observer: None,
            failed_registration: false,
            validation: None,
            work: None,
            restore_after_hide: false,
            disable_requested: false,
            icons: None,
            surfaces: None,
            target: None,
            reader: Default::default(),
        }
    }
    pub fn hidden(&self) -> bool {
        self.state.hidden()
    }
    pub fn phase(&self) -> Phase {
        self.state.phase()
    }
    pub fn bind(&mut self, controller: HWND) {
        if self.target.is_none() {
            self.target = Some(UiNotification::new(controller, READY));
        }
    }
    pub fn observe(&mut self, enabled: bool, controller: HWND) -> AppResult<()> {
        self.bind(controller);
        if enabled {
            self.disable_requested = false;
        }
        if !enabled
            && self.state.phase() == Phase::Visible
            && !self
                .observer
                .as_ref()
                .is_some_and(|observer| observer.context_held())
        {
            self.observer = None;
            return Ok(());
        }
        if self.observer.is_none() && !self.failed_registration {
            let host = super::super::desktop::find_host().ok_or("桌面手势宿主暂不可用")?;
            match Observer::start(controller, host.icons) {
                Ok(observer) => self.observer = Some(observer),
                Err(error) => {
                    self.failed_registration = true;
                    return Err(error);
                }
            }
        }
        if let Some(observer) = &self.observer {
            observer.mode(self.hidden(), self.scope.clone());
        }
        Ok(())
    }
    pub fn disable(&mut self) -> AppResult<()> {
        if self.disable_requested {
            return Ok(());
        }
        self.disable_requested = true;
        self.validation = None;
        self.menu = None;
        self.failed_registration = false;
        self.show()
    }
    pub fn gesture(&mut self, allowed: bool) -> AppResult<()> {
        let allowed = allowed || self.hidden();
        let Some(observer) = &self.observer else {
            return Ok(());
        };
        let Some(gesture) = observer.take() else {
            return Ok(());
        };
        if !allowed
            || self.validation.is_some()
            || self.work.is_some()
            || self.reader.busy()
            || !observer.current(&gesture)
            || unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount() }
                .wrapping_sub(gesture.pair.completed_at)
                > 1000
        {
            return Ok(());
        }
        let reader = self.reader.clone();
        let notify = self.target.as_ref().ok_or("桌面手势尚未初始化")?.notifier();
        self.validation = Some((
            gesture,
            BackgroundJob::start(
                "desktop-blank-validation",
                move || validate(&gesture, &reader).map_err(|e| e.to_string()),
                notify,
            )?,
        ));
        Ok(())
    }
    pub fn completed(&mut self, allowed: bool, controller: HWND) -> AppResult<()> {
        let allowed = allowed || self.hidden();
        if let Some((gesture, job)) = &self.validation {
            if let Some(result) = job.take_result() {
                let gesture = *gesture;
                let current =
                    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount() }
                        .wrapping_sub(gesture.pair.completed_at)
                        <= 1000
                        && self.observer.as_ref().is_some_and(|o| o.current(&gesture));
                self.validation = None;
                if result.map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?
                    && allowed
                    && current
                {
                    if gesture.context {
                        if self.state.hidden() {
                            self.menu = Some(gesture.pair.points[1]);
                        }
                    } else if self.state.hidden() {
                        self.show()?;
                    } else {
                        self.hide(controller)?;
                    }
                }
            }
        }
        let result = self.work.as_ref().and_then(|(_, job)| job.take_result());
        if let Some(result) = result {
            let (operation, _) = self.work.take().unwrap();
            match (operation, result) {
                (Operation::Hide(token), Ok(Work::Hidden(icons, original, scope))) => {
                    if self.state.hide_finished(token, Ok(original)) {
                        self.scope = scope;
                        self.icons = Some(icons);
                        if self.restore_after_hide {
                            self.show()?;
                        } else if let Err(error) =
                            self.surfaces.as_ref().ok_or("缺少桌面恢复入口")?.show()
                        {
                            self.show()?;
                            return Err(error);
                        }
                    }
                }
                (Operation::Hide(token), Err(error)) => {
                    self.state.hide_finished(token, Err(()));
                    self.restore_after_hide = false;
                    self.surfaces = None;
                    return Err(error.into());
                }
                (Operation::Show(token), Ok(Work::Shown)) => {
                    self.state.show_finished(token, true);
                    self.surfaces = None;
                    self.icons = None;
                }
                (Operation::Show(token), Err(error)) => {
                    self.state.show_finished(token, false);
                    return Err(error.into());
                }
                _ => return Err("桌面显隐后台结果无效".into()),
            }
        }
        Ok(())
    }
    pub fn hide(&mut self, controller: HWND) -> AppResult<()> {
        if self.state.phase() != Phase::Visible || self.work.is_some() {
            return Ok(());
        }
        let surfaces = restore_surface::Surfaces::create(controller)?;
        self.hide_with(surfaces)
    }
    fn hide_with(&mut self, surfaces: restore_surface::Surfaces) -> AppResult<()> {
        let notify = self.target.as_ref().ok_or("桌面手势尚未初始化")?.notifier();
        let factory = self.factory.clone();
        let job = BackgroundJob::start(
            "desktop-hide",
            move || {
                let scope = Arc::new(scope::HiddenScope::prepare());
                let mut guard = factory(None).map_err(|e| e.to_string())?;
                let original = guard.visible().map_err(|e| e.to_string())?;
                guard.hide(original).map_err(|e| e.to_string())?;
                Ok(Work::Hidden(Arc::new(Mutex::new(guard)), original, scope))
            },
            notify,
        )?;
        let token = self.state.begin_hide().ok_or("桌面隐藏状态已改变")?;
        self.restore_after_hide = false;
        self.surfaces = Some(surfaces);
        self.work = Some((Operation::Hide(token), job));
        Ok(())
    }
    pub fn take_menu(&mut self) -> Option<restore_surface::ContextMenu> {
        let point = self.menu.take()?;
        self.hidden().then_some(())?;
        self.surfaces.as_ref()?.context_menu(point)
    }
    pub fn show(&mut self) -> AppResult<()> {
        self.validation = None;
        self.menu = None;
        if matches!(self.state.phase(), Phase::Hiding(_)) {
            // Serialize recovery with this worker: starting another capture
            // before it releases the old interval could capture our own hide.
            self.restore_after_hide = true;
            return Ok(());
        }
        let Some(original) = self.state.original() else {
            return Ok(());
        };
        if !matches!(self.state.phase(), Phase::Hidden(_)) {
            return Ok(());
        }
        let icons = self.icons.as_ref().ok_or("桌面图标恢复服务不存在")?.clone();
        let notify = self.target.as_ref().ok_or("桌面手势尚未初始化")?.notifier();
        let factory = self.factory.clone();
        let job = BackgroundJob::start(
            "desktop-show",
            move || {
                let mut guard = icons.lock().unwrap_or_else(|poison| poison.into_inner());
                if !guard.healthy() {
                    *guard = factory(Some(original)).map_err(|e| e.to_string())?;
                }
                guard.restore(original).map_err(|e| e.to_string())?;
                Ok(Work::Shown)
            },
            notify,
        )?;
        let (token, _) = self.state.begin_show().ok_or("桌面恢复状态已改变")?;
        self.work = Some((Operation::Show(token), job));
        Ok(())
    }
    pub fn host_changed(&mut self) -> AppResult<()> {
        self.disable_requested = false;
        self.observer = None;
        self.failed_registration = false;
        self.disable()
    }
}
