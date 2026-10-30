use super::{AppResult, ports::DesktopIcons};

/// Owns a single enable/disable interval. Temporary hiding keeps this interval and
/// its original icon state; disabling ends it without changing saved layouts.
pub struct DesktopSession {
    icons: Option<Box<dyn DesktopIcons>>,
    original: Option<bool>,
    enabled: bool,
    shown: bool,
}
impl DesktopSession {
    pub fn new(icons: Option<Box<dyn DesktopIcons>>) -> Self {
        Self {
            icons,
            original: None,
            enabled: false,
            shown: false,
        }
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn boxes_visible(&self) -> bool {
        self.enabled && self.shown
    }
    pub fn enable(&mut self) -> AppResult<()> {
        if self.enabled {
            return Ok(());
        }
        if let Some(icons) = &mut self.icons {
            if self.original.is_none() {
                self.original = Some(icons.visible()?);
            }
            icons.hide(self.original.expect("captured before hide"))?;
        }
        self.enabled = true;
        self.shown = true;
        Ok(())
    }
    pub fn toggle_boxes(&mut self) {
        if self.enabled {
            self.shown = !self.shown;
        }
    }
    pub fn set_boxes_visible(&mut self, shown: bool) {
        self.shown = self.enabled && shown;
    }
    pub fn disable(&mut self) -> AppResult<()> {
        self.enabled = false;
        self.shown = false;
        self.restore()
    }
    /// Called on host recovery. Never capture the hidden replacement as the user's
    /// original preference; preserve the value from the start of this interval.
    pub fn reconcile(&mut self) -> AppResult<()> {
        if self.enabled {
            if let Some(icons) = &mut self.icons {
                icons.hide(self.original.expect("enabled interval has original state"))?;
            }
            Ok(())
        } else {
            self.restore()
        }
    }
    fn restore(&mut self) -> AppResult<()> {
        if let (Some(original), Some(icons)) = (self.original, &mut self.icons) {
            icons.restore(original)?;
            self.original = None;
        }
        Ok(())
    }
}
impl Drop for DesktopSession {
    fn drop(&mut self) {
        if let Err(error) = self.restore() {
            eprintln!("恢复系统桌面图标失败：{error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    #[derive(Default)]
    struct Probe {
        visible: bool,
        fail: bool,
        writes: Vec<bool>,
    }
    struct Icons(Rc<RefCell<Probe>>);
    impl DesktopIcons for Icons {
        fn visible(&self) -> AppResult<bool> {
            Ok(self.0.borrow().visible)
        }
        fn hide(&mut self, _: bool) -> AppResult<()> {
            self.write(false)
        }
        fn restore(&mut self, original: bool) -> AppResult<()> {
            self.write(original)
        }
    }
    impl Icons {
        fn write(&mut self, visible: bool) -> AppResult<()> {
            let mut probe = self.0.borrow_mut();
            if probe.fail {
                return Err("host unavailable".into());
            }
            probe.writes.push(visible);
            probe.visible = visible;
            Ok(())
        }
    }
    #[test]
    fn hide_disable_and_drop_restore_both_original_states() {
        for original in [false, true] {
            let probe = Rc::new(RefCell::new(Probe {
                visible: original,
                ..Default::default()
            }));
            {
                let mut session = DesktopSession::new(Some(Box::new(Icons(probe.clone()))));
                session.enable().unwrap();
                session.toggle_boxes();
                assert!(session.enabled());
                assert!(!session.boxes_visible());
                assert!(!probe.borrow().visible);
                // Replacement Explorer host starts visible; original must not change.
                probe.borrow_mut().visible = true;
                session.reconcile().unwrap();
                session.disable().unwrap();
                assert_eq!(probe.borrow().visible, original);
                session.toggle_boxes();
                assert!(!session.enabled());
                session.enable().unwrap();
            }
            assert_eq!(probe.borrow().visible, original);
        }
    }
    #[test]
    fn failed_restore_is_retained_for_retry_and_failed_enable_is_not_committed() {
        let probe = Rc::new(RefCell::new(Probe {
            visible: true,
            fail: true,
            ..Default::default()
        }));
        let mut session = DesktopSession::new(Some(Box::new(Icons(probe.clone()))));
        assert!(session.enable().is_err());
        assert!(!session.enabled());
        probe.borrow_mut().fail = false;
        session.enable().unwrap();
        probe.borrow_mut().fail = true;
        assert!(session.disable().is_err());
        assert!(!session.boxes_visible());
        probe.borrow_mut().fail = false;
        session.reconcile().unwrap();
        assert!(probe.borrow().visible);
    }
}
