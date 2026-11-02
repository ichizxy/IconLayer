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
            return if self.icons.as_ref().is_some_and(|icons| !icons.healthy()) {
                self.fail_closed("图标恢复服务已失效，已停止桌面接管".into())
            } else {
                Ok(())
            };
        }
        if let Some(icons) = &mut self.icons {
            if self.original.is_none() {
                self.original = Some(icons.visible()?);
            }
        }
        if let Err(error) = self.hide_checked() {
            return self.fail_closed(error);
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
    /// Stop displaying our surfaces during host reconstruction, but keep the
    /// original preference until this enable interval explicitly ends. A new
    /// Explorer host may start visible even when the original was hidden.
    pub fn suspend(&mut self) -> AppResult<()> {
        self.enabled = false;
        self.shown = false;
        if let (Some(original), Some(icons)) = (self.original, &mut self.icons) {
            icons.restore(original)?;
        }
        Ok(())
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
            if let Err(error) = self.hide_checked() {
                return self.fail_closed(error);
            }
            Ok(())
        } else {
            self.restore()
        }
    }
    fn hide_checked(&mut self) -> AppResult<()> {
        if let Some(icons) = &mut self.icons {
            if !icons.healthy() {
                return Err("图标恢复服务不可用，未提交桌面接管".into());
            }
            icons.hide(self.original.expect("captured before hide"))?;
            if !icons.healthy() {
                return Err("排除原生图标时恢复服务失效，未提交桌面接管".into());
            }
        }
        Ok(())
    }
    fn fail_closed(&mut self, error: Box<dyn std::error::Error + Send + Sync>) -> AppResult<()> {
        self.enabled = false;
        self.shown = false;
        // A native call can mutate visibility and still report failure. Restore
        // immediately; retain the original obligation if restoration also fails.
        match self.restore() {
            Ok(()) => Err(error),
            Err(restore) => Err(format!("{error}；原生桌面恢复待重试：{restore}").into()),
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
        partial_hide_failure: bool,
        fail_restore: bool,
        unhealthy: bool,
        fail_health_after_hide: bool,
        writes: Vec<bool>,
    }
    struct Icons(Rc<RefCell<Probe>>);
    impl DesktopIcons for Icons {
        fn healthy(&self) -> bool {
            !self.0.borrow().unhealthy
        }
        fn visible(&self) -> AppResult<bool> {
            Ok(self.0.borrow().visible)
        }
        fn hide(&mut self, _: bool) -> AppResult<()> {
            self.write(false)?;
            let mut probe = self.0.borrow_mut();
            if probe.fail_health_after_hide {
                probe.unhealthy = true;
            }
            if probe.partial_hide_failure {
                return Err("hide failed after mutation".into());
            }
            Ok(())
        }
        fn restore(&mut self, original: bool) -> AppResult<()> {
            if self.0.borrow().fail_restore {
                return Err("restore unavailable".into());
            }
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
    #[test]
    fn partial_hide_failure_immediately_restores_without_committing_enable() {
        for original in [false, true] {
            let probe = Rc::new(RefCell::new(Probe {
                visible: original,
                partial_hide_failure: true,
                ..Default::default()
            }));
            let mut session = DesktopSession::new(Some(Box::new(Icons(probe.clone()))));
            assert!(session.enable().is_err());
            assert!(!session.enabled());
            assert!(!session.boxes_visible());
            assert_eq!(probe.borrow().visible, original);
            assert_eq!(probe.borrow().writes, vec![false, original]);
            assert_eq!(session.original, None);
            // Once disarmed, Drop must not overwrite a later user's choice.
            probe.borrow_mut().visible = !original;
            drop(session);
            assert_eq!(probe.borrow().visible, !original);
        }
    }
    #[test]
    fn failed_recovery_disables_view_and_retains_original_until_restore_succeeds() {
        for original in [false, true] {
            let probe = Rc::new(RefCell::new(Probe {
                visible: original,
                ..Default::default()
            }));
            let mut session = DesktopSession::new(Some(Box::new(Icons(probe.clone()))));
            session.enable().unwrap();
            {
                let mut p = probe.borrow_mut();
                p.visible = true; // replacement host, never the saved preference
                p.partial_hide_failure = true;
                p.fail_restore = true;
            }
            let error = session.reconcile().unwrap_err().to_string();
            assert!(error.contains("恢复待重试"));
            assert!(!session.enabled());
            assert!(!session.boxes_visible());
            assert_eq!(session.original, Some(original));
            probe.borrow_mut().fail_restore = false;
            session.reconcile().unwrap();
            assert_eq!(probe.borrow().visible, original);
            assert_eq!(session.original, None);
        }
    }
    #[test]
    fn suspended_host_recovery_keeps_original_preference_across_replacement_and_retry() {
        for original in [false, true] {
            let probe = Rc::new(RefCell::new(Probe {
                visible: original,
                ..Default::default()
            }));
            let mut session = DesktopSession::new(Some(Box::new(Icons(probe.clone()))));
            session.enable().unwrap();
            probe.borrow_mut().fail_restore = true;
            assert!(session.suspend().is_err());
            assert!(!session.enabled());
            assert!(!session.boxes_visible());
            assert_eq!(session.original, Some(original));
            probe.borrow_mut().fail_restore = false;
            session.suspend().unwrap();
            assert_eq!(probe.borrow().visible, original);
            // Explorer restarts with its default; this is not a new user choice.
            probe.borrow_mut().visible = true;
            session.enable().unwrap();
            assert!(!probe.borrow().visible);
            session.disable().unwrap();
            assert_eq!(probe.borrow().visible, original);
            assert_eq!(session.original, None);
        }
    }
    #[test]
    fn disabling_while_suspended_ends_obligation_without_overwriting_later_changes() {
        let probe = Rc::new(RefCell::new(Probe {
            visible: true,
            ..Default::default()
        }));
        let mut session = DesktopSession::new(Some(Box::new(Icons(probe.clone()))));
        session.enable().unwrap();
        session.suspend().unwrap();
        session.disable().unwrap();
        probe.borrow_mut().visible = false;
        drop(session);
        assert!(!probe.borrow().visible);
    }
    #[test]
    fn guard_health_loss_cannot_leave_a_committed_takeover() {
        for phase in 0..3 {
            let probe = Rc::new(RefCell::new(Probe {
                visible: true,
                unhealthy: phase == 0,
                fail_health_after_hide: phase == 1,
                ..Default::default()
            }));
            let mut session = DesktopSession::new(Some(Box::new(Icons(probe.clone()))));
            if phase == 2 {
                session.enable().unwrap();
                probe.borrow_mut().unhealthy = true;
            }
            assert!(session.enable().is_err());
            assert!(!session.enabled());
            assert!(!session.boxes_visible());
            assert!(probe.borrow().visible);
            if phase == 0 {
                assert!(!probe.borrow().writes.contains(&false));
            }
        }
    }
}
