//! Service-chain study: use real menu consumers. Never replace the site of
//! the browser or Shell view. Never obtain an interface from a window message.
use super::*;
use std::ptr;
use windows::{
    Win32::System::Ole::IObjectWithSite,
    core::{GUID, HRESULT},
};

mod association;
mod provider;
pub(in crate::check) use provider::Phase;
use provider::Target;

impl Host {
    pub(in crate::check) fn active(&self, ids: &[usize]) -> AppResult<IShellView> {
        verify!(self.experiment == Experiment::Services);
        self.verify(ids)?;
        Ok(self.view.clone())
    }

    pub(in crate::check) fn site_origin(&self, site: &IUnknown) -> AppResult<&'static str> {
        verify!(self.experiment == Experiment::Services);
        let same = |other: &IUnknown| site.as_raw() == other.as_raw();
        Ok(if same(&identity(&self.view)?) {
            "active_view"
        } else if same(&identity(&self.browser.control)?) {
            "browser_control"
        } else {
            "other"
        })
    }

    pub(in crate::check) fn check_browser(
        &self,
        browser: &IShellBrowser,
        ids: &[usize],
    ) -> AppResult<bool> {
        self.verify(ids)?;
        let expected = self.browser.control.cast::<IShellBrowser>().map_err(hr)?;
        if identity(browser)?.as_raw() != identity(&expected)?.as_raw() {
            return Ok(false);
        }
        let view = unsafe { browser.QueryActiveShellView() }.map_err(hr)?;
        verify!(identity(&view)?.as_raw() == identity(&self.view)?.as_raw());
        verify!(unsafe { view.GetWindow() }.map_err(hr)? == self.hwnd);
        self.check_folder(&view.cast().map_err(hr)?, ids)
    }

    pub(in crate::check) fn check_folder(
        &self,
        folder: &IFolderView,
        ids: &[usize],
    ) -> AppResult<bool> {
        self.verify(ids)?;
        if identity(folder)?.as_raw() != identity(&self.current()?)?.as_raw() {
            return Ok(false);
        }
        let folder = folder.cast::<IFolderView2>().map_err(hr)?;
        let pair = &self.browser.gate.pair;
        pair.folder(&folder)?;
        pair.all(&folder)?;
        pair.selection(&self.view, &folder, ids, false)?;
        self.verify(ids)?;
        Ok(true)
    }

    fn controls(&self, p: &IServiceProvider, ids: &[usize]) -> AppResult<()> {
        unsafe {
            let browser = p.QueryService(&SID_STopLevelBrowser).map_err(hr)?;
            verify!(self.check_browser(&browser, ids)?);
            let folder = p.QueryService(&IFolderView::IID).map_err(hr)?;
            verify!(self.check_folder(&folder, ids)?);
            let folder2: IFolderView2 = p.QueryService(&IFolderView::IID).map_err(hr)?;
            verify!(self.check_folder(&folder2, ids)?);
            for (sid, iid) in [
                (SID_SInPlaceBrowser, IShellBrowser::IID),
                (ICommDlgBrowser::IID, ICommDlgBrowser::IID),
                (SID_SCommDlgBrowser, IShellBrowser::IID),
                (GUID::zeroed(), IShellBrowser::IID),
                (IFolderView::IID, IShellBrowser::IID),
                (SID_STopLevelBrowser, IFolderView::IID),
            ] {
                let mut out = ptr::null_mut();
                let status = (p.vtable().QueryService)(p.as_raw(), &sid, &iid, &mut out);
                verify!(status == E_NOINTERFACE && out.is_null());
            }
        }
        Ok(())
    }

    pub(in crate::check) fn install(
        &self,
        natural: &IContextMenu,
        candidate: &IContextMenu,
        ids: &[usize],
    ) -> AppResult<Option<Site<'_>>> {
        self.verify(ids)?;
        verify!(self.experiment == Experiment::Services);
        let menu = identity(candidate)?;
        if menu.as_raw() == identity(natural)?.as_raw() || self.site_origin(&menu)? != "other" {
            println!(r#"{{"install":"skipped","reason":"shared_identity"}}"#);
            return Ok(None);
        }
        let binding = match candidate.cast::<IObjectWithSite>() {
            Ok(binding) => binding,
            Err(e) => {
                println!(
                    r#"{{"install":"skipped","qi_site_hr":"0x{:08x}"}}"#,
                    e.code().0
                );
                return Ok(None);
            }
        };
        verify!(identity(&binding)?.as_raw() == menu.as_raw());
        let before = read(&binding);
        let origin = match &before.site {
            Some(previous) => self.site_origin(previous)?,
            None if before.absent() => "none",
            None => "unknown",
        };
        println!(
            r#"{{"candidate_original":"{origin}","original_site_hr":"0x{:08x}"}}"#,
            before.code.0
        );
        if !matches!(origin, "active_view" | "browser_control" | "none") {
            return Ok(None);
        }
        let target = Target::new(self)?;
        let provider = target.provider();
        self.controls(&provider, ids)?;
        let bridge = identity(&provider)?;
        self.verify(ids)?;
        verify!(read(&binding).matches(&before));
        let mut installed = Site {
            host: self,
            ids: ids.to_owned(),
            binding,
            before,
            bridge,
            target,
            armed: true,
        };
        installed.phase(Phase::Install);
        let code = write(&installed.binding, Some(&installed.bridge));
        let after = read(&installed.binding);
        let bound = after
            .site
            .as_ref()
            .is_some_and(|site| installed.is_bridge(site));
        println!(
            r#"{{"set_site_hr":"0x{:08x}","get_site_hr":"0x{:08x}","is_bridge":{bound}}}"#,
            code.0, after.code.0
        );
        if code != S_OK || !bound {
            if after.matches(&installed.before) {
                // No change: a second, unsupported SetSite is unnecessary.
                installed.target.live.set(false);
                installed.armed = false;
                installed.target.report();
                println!(r#"{{"install":"unavailable","original_unchanged":true}}"#);
                self.verify(ids)?;
            } else {
                installed.close()?;
            }
            return Ok(None);
        }
        installed.phase(Phase::Validate);
        if let Err(e) = self.verify(ids) {
            installed.close()?;
            return Err(e);
        }
        installed.phase(Phase::Caller);
        Ok(Some(installed))
    }
}

struct State {
    code: HRESULT,
    site: Option<IUnknown>,
    null: bool,
}

impl State {
    fn absent(&self) -> bool {
        self.code == E_FAIL && self.null
    }
    fn matches(&self, other: &Self) -> bool {
        match (&self.site, &other.site) {
            (Some(a), Some(b)) => a.as_raw() == b.as_raw(),
            _ => self.absent() && other.absent(),
        }
    }
}

fn read(binding: &IObjectWithSite) -> State {
    let mut raw = ptr::null_mut();
    let code = unsafe { (binding.vtable().GetSite)(binding.as_raw(), &IUnknown::IID, &mut raw) };
    let site = if code == S_OK && !raw.is_null() {
        Some(unsafe { IUnknown::from_raw(raw) })
    } else {
        None
    };
    State {
        code,
        site,
        null: raw.is_null(),
    }
}

fn write(binding: &IObjectWithSite, site: Option<&IUnknown>) -> HRESULT {
    let ptr = site.map_or(ptr::null_mut(), |site| site.as_raw());
    unsafe { (binding.vtable().SetSite)(binding.as_raw(), ptr) }
}

/// Holds the original site until the same menu confirms restoration. Only
/// this guard owns the live service target; the COM provider holds a Weak.
pub(in crate::check) struct Site<'a> {
    host: &'a Host,
    ids: Vec<usize>,
    binding: IObjectWithSite,
    before: State,
    bridge: IUnknown,
    target: Rc<Target>,
    armed: bool,
}

impl Site<'_> {
    pub fn is_bridge(&self, site: &IUnknown) -> bool {
        site.as_raw() == self.bridge.as_raw()
    }
    pub fn phase(&self, phase: Phase) {
        self.target.phase.set(phase);
    }
    pub fn during<T>(&self, phase: Phase, work: impl FnOnce() -> T) -> T {
        let last = self.target.phase.replace(phase);
        let result = work();
        self.phase(last);
        result
    }
    fn restore(&mut self) -> AppResult<(HRESULT, HRESULT)> {
        self.phase(Phase::Restore);
        self.target.live.set(false);
        let status = write(&self.binding, self.before.site.as_ref());
        let restored = read(&self.binding);
        self.armed = false;
        if status != S_OK || !restored.matches(&self.before) {
            return Err(format!(
                "菜单站点恢复核验失败：SetSite=0x{:08x}, GetSite=0x{:08x}",
                status.0, restored.code.0
            ));
        }
        Ok((status, restored.code))
    }
    pub fn close(mut self) -> AppResult<()> {
        let restored = self.restore();
        self.phase(Phase::RevokedControl);
        let provider = self.bridge.cast::<IServiceProvider>().map_err(hr)?;
        let mut out = ptr::null_mut();
        let status = unsafe {
            (provider.vtable().QueryService)(
                provider.as_raw(),
                &SID_STopLevelBrowser,
                &IShellBrowser::IID,
                &mut out,
            )
        };
        self.target.report();
        let (set, get) = restored?;
        verify!(status == E_NOINTERFACE && out.is_null());
        println!(
            r#"{{"restore_site_hr":"0x{:08x}","restored_get_site_hr":"0x{:08x}","original_restored":true,"bridge_revoked":true}}"#,
            set.0, get.0
        );
        self.host.verify(&self.ids)
    }
}

impl Drop for Site<'_> {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.restore();
        }
    }
}

#[test]
fn only_explicit_missing_site_may_be_cleared() {
    let state = |code, null| State {
        code,
        site: None,
        null,
    };
    let absent = state(E_FAIL, true);
    assert!(absent.matches(&absent));
    for unknown in [
        state(E_FAIL, false),
        state(E_NOINTERFACE, true),
        state(S_FALSE, true),
        state(S_OK, true),
    ] {
        assert!(!unknown.absent());
        assert!(!unknown.matches(&absent));
        assert!(!unknown.matches(&unknown));
    }
}
