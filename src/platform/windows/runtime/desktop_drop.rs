use super::*;

/// Temporary desktop-layer receivers exist only inside our own OLE source loop.
/// Normal apps remain above them. Destruction runs on success, cancel and errors;
/// idle wallpaper/desktop input is never covered by these receivers.
pub(super) struct DesktopTargets {
    pub(super) windows: Vec<Rc<RefCell<State>>>,
}
impl DesktopTargets {
    pub fn new(port: &workspace::Port) -> AppResult<Self> {
        if port.has_desktop_surfaces() {
            return Ok(Self {
                windows: Vec::new(),
            });
        }
        let native = port.native_regions.read()?;
        let host = desktop::find_host().ok_or("桌面宿主不可用，已取消拖放")?;
        let mut targets = Self {
            windows: Vec::new(),
        };
        for monitor in desktop::monitors() {
            let mut app = BoxSession::preview(String::new());
            app.capture_desktop_drop = true;
            app.presentation.desktop = Some(Default::default());
            app.layout = crate::domain::layout::BoxLayout {
                rect: monitor.work,
                monitor: monitor.name,
                collapsed: false,
                opacity: 0,
                pass_blank: false,
            };
            let mut state = State::new(app, host.parent, Config::default(), false);
            state.workspace = Some(port.clone());
            state.controller = port.controller();
            state.group_kind = Some(crate::domain::organizer::GroupKind::Classification);
            let cell = Rc::new(RefCell::new(state));
            cell.borrow_mut().identity = Rc::as_ptr(&cell);
            cell.borrow_mut().weak = Rc::downgrade(&cell);
            targets.windows.push(cell.clone());
            host::recover(&cell);
            {
                let mut state = cell.borrow_mut();
                state.app.desktop_drop_holes =
                    crate::platform::windows::native_desktop::regions::local(state.front, &native)?;
                // Status changes can redraw a receiver during OLE. Keep the
                // holes in session state so every region rebuild preserves them.
                state.redraw();
            }
            let state = cell.borrow();
            if let Some(error) = &state.error {
                return Err(error.clone().into());
            }
            unsafe {
                ShowWindow(state.back, SW_HIDE);
                SetWindowPos(
                    state.front,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        port.raise_boxes();
        Ok(targets)
    }
}
impl Drop for DesktopTargets {
    fn drop(&mut self) {
        for cell in &self.windows {
            cell.borrow_mut().destroy_surfaces();
        }
    }
}
