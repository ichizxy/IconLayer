//! Raw identity comparison only. A service reply cannot authorize its use,
//! determine eligibility for SetSite or promote an unrecognized view site.
use super::*;

// ShlGuid.h: SID_SShellBrowser == IID_IShellBrowser (not SID_STopLevelBrowser).
// ShObjIdl_core.h: SID_SFolderView and SID_SExplorerBrowserFrame are aliases.
const SERVICES: [GUID; 5] = [
    SID_STopLevelBrowser,
    IFolderView::IID,
    IShellBrowser::IID,
    ICommDlgBrowser::IID,
    SID_SCommDlgBrowser,
];

impl Host {
    pub(in crate::check) fn compare_sites(
        &self,
        ids: &[usize],
        observed: Option<&IUnknown>,
    ) -> AppResult<()> {
        let view = identity(&self.active(ids)?)?;
        let browser = identity(&self.browser.control)?;
        for (source, origin) in [("browser_control", &browser), ("active_view", &view)] {
            let provider = match origin.cast::<IServiceProvider>() {
                Ok(p) => p,
                Err(e) => {
                    println!(
                        r#"{{"association":"{source}","provider_hr":"0x{:08x}"}}"#,
                        e.code().0
                    );
                    continue;
                }
            };
            verify!(identity(&provider)?.as_raw() == origin.as_raw());
            for sid in SERVICES {
                self.verify(ids)?;
                let label = provider::service_name(sid);
                let mut raw = ptr::null_mut();
                let code = unsafe {
                    (provider.vtable().QueryService)(
                        provider.as_raw(),
                        &sid,
                        &IUnknown::IID,
                        &mut raw,
                    )
                };
                if code.is_err() && raw.is_null() {
                    println!(
                        r#"{{"association":"{source}","service":"{label}","iid":"IUnknown","hr":"0x{:08x}","matches":null}}"#,
                        code.0
                    );
                    continue;
                }
                verify!(code == S_OK && !raw.is_null());
                // Own the returned AddRef, compare while all identities are
                // held, then Release. Never QI or call a service on this value.
                let reply = unsafe { IUnknown::from_raw(raw) };
                let same_site = observed.map_or("null", |site| {
                    if reply.as_raw() == site.as_raw() {
                        "true"
                    } else {
                        "false"
                    }
                });
                println!(
                    r#"{{"association":"{source}","service":"{label}","iid":"IUnknown","hr":"0x{:08x}","matches":{{"view_site":{same_site},"active_view":{},"browser_control":{}}}}}"#,
                    code.0,
                    reply.as_raw() == view.as_raw(),
                    reply.as_raw() == browser.as_raw()
                );
            }
        }
        self.verify(ids)
    }
}

#[test]
fn service_aliases_are_not_extra_samples() {
    for (index, sid) in SERVICES.iter().enumerate() {
        assert!(!SERVICES[..index].contains(sid));
        assert_ne!(provider::service_name(*sid), "other");
    }
}
