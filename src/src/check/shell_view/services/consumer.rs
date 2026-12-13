//! Active measurements starting at an actual view or menu. A successful
//! GetSite alone says nothing about service resolution or spontaneous calls.
use super::{AppResult, Host, Site};
use std::ptr;
use windows::{
    Win32::{
        Foundation::{E_FAIL, S_OK},
        System::{Com::IServiceProvider, Ole::IObjectWithSite},
        UI::Shell::{IFolderView, IShellBrowser, SID_STopLevelBrowser},
    },
    core::{GUID, HRESULT, IUnknown, Interface},
};

enum Call<'a> {
    Interface(&'a IUnknown),
    Site(&'a IObjectWithSite),
    Service(&'a IServiceProvider, &'a GUID),
}

// Retain the original HRESULT, including a missing interface versus a
// missing site. Never turn an unexpected out parameter into a reference.
fn has_value(hr: HRESULT, nonnull: bool) -> AppResult<bool> {
    match (hr, nonnull) {
        (S_OK, true) => Ok(true),
        (code, false) if code.is_err() => Ok(false),
        _ => Err(format!("服务回执不一致：0x{:08x}，非空={nonnull}", hr.0)),
    }
}

fn call<T: Interface>(method: Call<'_>) -> AppResult<(HRESULT, Option<T>)> {
    let mut raw = ptr::null_mut();
    // The requested IID and the type owning the AddRef'd result are always
    // the same. No window-message value or untyped caller input enters here.
    let hr = unsafe {
        match method {
            Call::Interface(obj) => obj.query(&T::IID, &mut raw),
            Call::Site(obj) => (obj.vtable().GetSite)(obj.as_raw(), &T::IID, &mut raw),
            Call::Service(obj, sid) => {
                (obj.vtable().QueryService)(obj.as_raw(), sid, &T::IID, &mut raw)
            }
        }
    };
    let value = has_value(hr, !raw.is_null())?.then(|| unsafe { T::from_raw(raw) });
    Ok((hr, value))
}

pub(super) fn identity<T: Interface>(value: &T) -> AppResult<IUnknown> {
    value
        .cast()
        .map_err(|e| format!("服务对象缺少 IUnknown：0x{:08x}", e.code().0))
}

// "same" is null if the call did not return an object. A false value is
// different: the interface was returned but failed the COM identity gate.
#[derive(Clone, Copy, PartialEq)]
struct Reply {
    hr: HRESULT,
    same: Option<bool>,
}

impl Reply {
    fn json(self) -> String {
        let same = self
            .same
            .map_or("null", |b| if b { "true" } else { "false" });
        format!(r#"{{"hr":"0x{:08x}","same":{same}}}"#, self.hr.0)
    }
}

fn service<T: Interface>(
    provider: &IServiceProvider,
    sid: &GUID,
    check: impl FnOnce(&T) -> AppResult<bool>,
) -> AppResult<Reply> {
    let (hr, obj) = call::<T>(Call::Service(provider, sid))?;
    Ok(Reply {
        hr,
        same: obj.as_ref().map(check).transpose()?,
    })
}

#[derive(PartialEq)]
struct Route {
    provider: Reply,
    browser: Option<Reply>,
    folder: Option<Reply>,
}

impl Route {
    fn read(root: &IUnknown, host: &Host, ids: &[usize]) -> AppResult<Self> {
        let (hr, provider) = call::<IServiceProvider>(Call::Interface(root))?;
        let same = provider
            .as_ref()
            .map(identity)
            .transpose()?
            .as_ref()
            .map(|p| p.as_raw() == root.as_raw());
        let mut route = Self {
            provider: Reply { hr, same },
            browser: None,
            folder: None,
        };
        if let Some(provider) = provider
            && same == Some(true)
        {
            route.browser = Some(service(
                &provider,
                &SID_STopLevelBrowser,
                |b: &IShellBrowser| host.check_browser(b, ids),
            )?);
            // In ShObjIdl_core.h, SID_SFolderView aliases IID_IFolderView.
            route.folder = Some(service(&provider, &IFolderView::IID, |f: &IFolderView| {
                host.check_folder(f, ids)
            })?);
        }
        Ok(route)
    }

    fn rejected(&self) -> bool {
        [Some(self.provider), self.browser, self.folder]
            .into_iter()
            .flatten()
            .any(|r| r.same == Some(false))
    }

    fn complete(&self) -> bool {
        [self.browser, self.folder]
            .into_iter()
            .all(|r| r.is_some_and(|r| r.same == Some(true)))
    }

    fn json(&self) -> String {
        let show = |v: Option<Reply>| v.map_or_else(|| "null".to_owned(), Reply::json);
        format!(
            r#"{{"provider":{},"browser":{},"folder":{}}}"#,
            self.provider.json(),
            show(self.browser),
            show(self.folder)
        )
    }
}

pub(super) struct Reading {
    direct: Route,
    via: Option<Route>,
    with_site: HRESULT,
    site_hr: Option<HRESULT>,
    site: Option<IUnknown>,
    origin: &'static str,
}

impl Reading {
    pub(super) fn view_site(&self) -> Option<&IUnknown> {
        self.site.as_ref()
    }

    pub fn rejected(&self) -> bool {
        matches!(self.origin, "other" | "wrong_site_interface")
            || self.direct.rejected()
            || self.via.as_ref().is_some_and(Route::rejected)
    }

    pub fn same_site(&self, other: &Self) -> bool {
        self.with_site == other.with_site
            && self.site_hr == other.site_hr
            && self.site.as_ref().map(Interface::as_raw)
                == other.site.as_ref().map(Interface::as_raw)
    }

    pub fn same_routes(&self, other: &Self) -> bool {
        self.direct == other.direct && self.via == other.via
    }
}

pub(super) fn read(
    phase: &str,
    consumer: &str,
    object: &IUnknown,
    host: &Host,
    ids: &[usize],
    expected: Option<&Site>,
) -> AppResult<Reading> {
    let direct = Route::read(object, host, ids)?;
    let (with_site, link) = call::<IObjectWithSite>(Call::Interface(object))?;
    let (site_hr, site) = if let Some(link) = link
        && identity(&link)?.as_raw() == object.as_raw()
    {
        let (hr, value) = call::<IUnknown>(Call::Site(&link))?;
        (Some(hr), value)
    } else {
        (None, None)
    };
    let origin = match &site {
        Some(s) if expected.is_some_and(|b| b.is_bridge(s)) => "bridge",
        Some(s) => host.site_origin(s)?,
        None if site_hr == Some(E_FAIL) => "unset",
        None if site_hr.is_none() && with_site == S_OK => "wrong_site_interface",
        None if site_hr.is_none() => "no_interface",
        None => "unavailable",
    };
    // Query only a recognized site obtained from the consumer, never a
    // saved copy of the bridge or a pointer supplied as a fallback.
    let via = match (&site, origin) {
        (Some(s), "active_view" | "browser_control" | "bridge") => Some(Route::read(s, host, ids)?),
        _ => None,
    };
    let site_result =
        site_hr.map_or_else(|| "null".to_owned(), |hr| format!(r#""0x{:08x}""#, hr.0));
    println!(
        r#"{{"phase":"{phase}","consumer":"{consumer}","actor":"caller","direct":{},"iows_hr":"0x{:08x}","get_site_hr":{site_result},"origin":"{origin}","via_site":{}}}"#,
        direct.json(),
        with_site.0,
        via.as_ref().map_or_else(|| "null".to_owned(), Route::json)
    );
    if expected.is_some() {
        verify!(origin == "bridge" && via.as_ref().is_some_and(Route::complete));
    }
    Ok(Reading {
        direct,
        via,
        with_site,
        site_hr,
        site,
        origin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_NOINTERFACE, S_FALSE};

    #[test]
    fn require_both_hresult_and_object() {
        assert_eq!(has_value(S_OK, true), Ok(true));
        assert_eq!(has_value(E_NOINTERFACE, false), Ok(false));
        for (hr, nonnull) in [(E_FAIL, true), (S_OK, false), (S_FALSE, false)] {
            assert!(has_value(hr, nonnull).is_err());
        }
    }

    #[test]
    fn missing_service_and_wrong_identity_are_distinct() {
        let present = Reply {
            hr: S_OK,
            same: Some(true),
        };
        let mut path = Route {
            provider: present,
            browser: Some(present),
            folder: Some(Reply {
                hr: E_NOINTERFACE,
                same: None,
            }),
        };
        assert!(!path.complete() && !path.rejected());
        path.folder = Some(Reply {
            hr: S_OK,
            same: Some(false),
        });
        assert!(!path.complete() && path.rejected());
        path.folder = Some(present);
        assert!(path.complete() && !path.rejected());
    }
}
