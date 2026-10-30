use super::*;
use windows::core::w;
const PROPERTY: windows::core::PCWSTR = w!("DesktopOrganizer.NativeInput.View.v1");
pub(super) struct Identity {
    canonical: usize,
    window: HWND,
    token: Rc<u8>,
}
impl Identity {
    pub fn new(view: &IShellView) -> AppResult<Self> {
        let canonical: IUnknown = view.cast()?;
        let window = unsafe { view.GetWindow()? };
        Self::host(window, canonical.as_raw() as usize)
    }
    pub fn host(window: HWND, canonical: usize) -> AppResult<Self> {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        if process != std::process::id()
            || thread != unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
        {
            return Err("拒绝接管外部原生视图".into());
        }
        let token = Rc::new(0);
        unsafe {
            SetPropW(
                window,
                PROPERTY,
                Some(HANDLE(Rc::as_ptr(&token).cast_mut().cast())),
            )?;
        }
        Ok(Self {
            canonical,
            window,
            token,
        })
    }
    pub fn accepts(&self, view: &IShellView) -> bool {
        // QI checks identity without requesting any foreign selection data.
        view.cast::<IUnknown>()
            .is_ok_and(|identity| identity.as_raw() as usize == self.canonical)
            && self.valid()
    }
    pub fn valid(&self) -> bool {
        unsafe { GetPropW(self.window, PROPERTY).0 == Rc::as_ptr(&self.token).cast_mut().cast() }
    }
    pub fn invalidate(&self) {
        if self.valid() {
            unsafe {
                let _ = RemovePropW(self.window, PROPERTY);
            }
        }
    }
}
impl Drop for Identity {
    fn drop(&mut self) {
        self.invalidate();
    }
}
