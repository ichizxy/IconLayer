//! Restricted, in-process comparison with the adjacent upstream window walk.
//! A window-message result is never a COM reference. Only independently
//! acquired IShellBrowser interfaces are queried, retained and released.
use super::*;

fn reply_kind(value: usize, direct: usize, service: usize) -> &'static str {
    match value {
        0 => "zero",
        1 => "true_sentinel",
        v if v == direct && v == service => "matches_both",
        v if v == direct => "matches_direct",
        v if v == service => "matches_service",
        _ => "nonzero_unmatched",
    }
}

impl Host {
    fn frame(&self) -> AppResult<HWND> {
        let top = self.browser.gate.owner;
        outer(top)?;
        verify!(self.experiment == Experiment::Owner);
        verify!(class(self.hwnd, top)? == "SHELLDLL_DefView");
        let frame = unsafe { GetParent(self.hwnd) }.map_err(hr)?;
        verify!(class(frame, top)? == "ExplorerBrowserControl");
        verify!(unsafe { GetParent(frame) }.map_err(hr)? == top);
        verify!(unsafe { GetAncestor(self.hwnd, GA_ROOT) } == top);
        Ok(frame)
    }

    fn check_active(&self, browser: &IShellBrowser) -> AppResult<()> {
        let active = unsafe { browser.QueryActiveShellView() }.map_err(hr)?;
        verify!(identity(&active)? == identity(&self.view)?);
        verify!(unsafe { active.GetWindow() }.map_err(hr)? == self.hwnd);
        Ok(())
    }

    pub(in crate::check) fn owner_probe(&self, child: bool, ids: &[usize]) -> AppResult<HWND> {
        self.verify(ids)?;
        let top = self.browser.gate.owner;
        let frame = self.frame()?;
        let control = &self.browser.control;
        let direct = control.cast::<IShellBrowser>().map_err(hr)?;
        let services = control.cast::<IServiceProvider>().map_err(hr)?;
        let service =
            unsafe { services.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) }.map_err(hr)?;
        self.check_active(&direct)?;
        self.check_active(&service)?;
        let owner = if child { self.hwnd } else { top };
        let branch = if child {
            "explorer_class_with_parent"
        } else {
            "outside_explorer_class_gate"
        };
        println!(
            r#"{{"owner_probe":{},"view_chain":[["SHELLDLL_DefView",{}],["ExplorerBrowserControl",{}],["RustIconLayer.Preview",{}]],"adjacent_class_gate":"{branch}","direct_and_service_same_active_view":true}}"#,
            owner.0 as usize, self.hwnd.0 as usize, frame.0 as usize, top.0 as usize
        );
        let chain = [self.hwnd, frame, top];
        // The custom top-level is a counterfactual query, not a prediction
        // that any extension tries the browser path on it.
        for &hwnd in &chain[if child { 0 } else { 2 }..] {
            self.verify(ids)?;
            verify!(self.frame()? == frame);
            let value = unsafe { SendMessageW(hwnd, WM_USER + 7, Some(WPARAM(0)), Some(LPARAM(0))) }
                .0 as usize;
            let kind = reply_kind(value, direct.as_raw() as usize, service.as_raw() as usize);
            println!(
                r#"{{"query_window":{},"reply":"{kind}","counterfactual":{}}}"#,
                hwnd.0 as usize, !child
            );
            if value != 0 {
                break;
            }
        }
        self.verify(ids)?;
        verify!(self.frame()? == frame);
        self.check_active(&direct)?;
        self.check_active(&service)?;
        Ok(owner)
    }
}

#[test]
fn private_reply_is_not_a_com_reference() {
    assert_eq!(reply_kind(0, 0, 0), "zero");
    assert_eq!(reply_kind(1, 1, 1), "true_sentinel");
    assert_eq!(reply_kind(8, 8, 8), "matches_both");
    assert_eq!(reply_kind(8, 8, 16), "matches_direct");
    assert_eq!(reply_kind(16, 8, 16), "matches_service");
    assert_eq!(reply_kind(32, 8, 16), "nonzero_unmatched");
}
