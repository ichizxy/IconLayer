//! A is an untouched context menu, B is a different live menu for the same
//! selection. Never substitute A for an unavailable explicit-site trial.
use super::*;
use crate::check::view_host::services::{Phase, Site};
use windows::{
    Win32::UI::Shell::IContextMenu,
    core::{IUnknown, Interface},
};

mod consumer;
use consumer::{Reading, identity};

#[derive(Default)]
struct Counts {
    natural: usize,
    paired: usize,
    rejected: usize,
}

struct Sample<'a> {
    p: &'a Probe<'a>,
    pair: &'a Pair,
    host: &'a Host,
    phase: &'a str,
    ids: &'a [usize],
    at: POINT,
}

impl Sample<'_> {
    fn check(&self) -> AppResult<()> {
        check_view(self.p, self.pair, self.host, self.ids)?;
        verify!(owners::anchor(self.p.window.hwnd)? == self.at);
        Ok(())
    }

    fn read(&self, label: &str, obj: &IUnknown, site: Option<&Site<'_>>) -> AppResult<Reading> {
        let validate = || match site {
            Some(s) => s.during(Phase::Validate, || self.check()),
            None => self.check(),
        };
        validate()?;
        let result = consumer::read(self.phase, label, obj, self.host, self.ids, site)?;
        validate()?;
        Ok(result)
    }

    fn popup(&self, name: &str, menu: &IContextMenu, site: Option<&Site<'_>>) -> AppResult<Query> {
        let owner = self.host.hwnd();
        let outer = self.p.window.hwnd;
        let ids = self.ids;
        let items: Vec<_> = ids.iter().map(|&i| self.pair.files[i].clone()).collect();
        let req = Request {
            owner,
            items: &items,
            dir: &self.pair.dir,
            layer: false,
            at: self.at,
            keys: Mods::default(),
            mode: Mode::Native,
        };
        let source = if ids.is_empty() {
            "SVGIO_BACKGROUND"
        } else {
            "SVGIO_SELECTION"
        };
        println!(
            r#"{{"case":"{name}","requested":"native","source":"IShellView.{source}","owner":{},"at":[{},{}],"model":{ids:?},"bridge":{}}}"#,
            owner.0 as usize,
            self.at.x,
            self.at.y,
            site.is_some()
        );
        let validate = || match site {
            Some(s) => s.during(Phase::Validate, || self.check()),
            None => self.check(),
        };
        let mark = |phase| {
            if let Some(s) = site {
                s.phase(phase)
            }
        };
        let mut query = None;
        mark(Phase::Query);
        let result = probe::owner_popup(
            &req,
            menu.clone(),
            outer,
            owner,
            name,
            &validate,
            |root, span, ctx: &IContextMenu| {
                mark(Phase::Inspect);
                query = Some(Query::read(name, root, span, ctx)?);
                rows::children(name, root)?;
                mark(Phase::Popup);
                Ok(())
            },
        );
        mark(Phase::Caller);
        result?;
        validate()?;
        let query = query.ok_or("未取得菜单查询回执")?;
        println!(
            r#"{{"case":"{name}","provider":"system_classic","result":"cancelled","commands":0,"model_after":{ids:?},"focus":"outer","capture":false}}"#
        );
        Ok(query)
    }

    fn compare(&self, counts: &mut Counts) -> AppResult<()> {
        let (host, ids, phase) = (self.host, self.ids, self.phase);
        self.check()?;
        if !ids.is_empty() {
            let names: Vec<_> = ids
                .iter()
                .map(|&i| self.pair.files[i].source.clone())
                .collect();
            check_pidls(host, self.p.window.hwnd, &names, ids, phase)?;
        }
        let view = host.active(ids)?;
        let active = self.read("view", &identity(&view)?, None)?;
        host.compare_sites(ids, active.view_site())?;
        // Hold both menu objects concurrently: address reuse after Release
        // must not masquerade as two independent consumers.
        let a = host.context(ids)?;
        let b = host.context(ids)?;
        let (first, second) = (identity(&a)?, identity(&b)?);
        println!(
            r#"{{"phase":"{phase}","distinct_menus":{}}}"#,
            first.as_raw() != second.as_raw()
        );
        let left = format!("{phase}-natural");
        let right = format!("{phase}-explicit");
        let natural = self.read("natural", &first, None)?;
        let baseline = self.popup(&left, &a, None)?;
        counts.natural += 1;
        let original = self.read("candidate", &second, None)?;
        let mut rejected = active.rejected() || natural.rejected() || original.rejected();
        let installed = if original.rejected() {
            println!(r#"{{"install":"skipped","reason":"unrecognized_identity"}}"#);
            None
        } else {
            host.install(&a, &b, ids)?
        };
        let explicit = if let Some(site) = installed {
            let measured = (|| -> AppResult<Query> {
                let before = self.read("attached", &second, Some(&site))?;
                verify!(!before.rejected());
                let result = self.popup(&right, &b, Some(&site))?;
                let after = self.read("after_popup", &second, Some(&site))?;
                verify!(!after.rejected());
                Ok(result)
            })();
            // Explicit restoration has priority, including on popup errors.
            site.close()?;
            baseline.compare(&measured?, &left, &right);
            counts.paired += 1;
            true
        } else {
            false
        };
        let final_read = self.read("rechecked", &second, None)?;
        let same_site = original.same_site(&final_read);
        let same_routes = original.same_routes(&final_read);
        rejected |= final_read.rejected();
        counts.rejected += usize::from(rejected);
        println!(
            r#"{{"phase":"{phase}","explicit_popup":{explicit},"original_site_same":{same_site},"original_routes_same":{same_routes},"identity_rejected":{rejected}}}"#
        );
        verify!(same_site);
        Ok(())
    }
}

fn collect() -> AppResult<Counts> {
    verify!(crate::session::isolated());
    let pair = Pair::new(Study::Services)?;
    let p = pair.preview()?;
    check_model(&p, &pair, &[])?;
    let host = Host::for_services(p.window.hwnd, &pair.root, &pair.paths)?;
    let at = owners::anchor(p.window.hwnd)?;
    let mut counts = Counts::default();
    drive(&pair, p, host, |p, host, phase, ids| {
        Sample {
            p,
            pair: &pair,
            host,
            phase,
            ids,
            at,
        }
        .compare(&mut counts)
    })?;
    Ok(counts)
}

pub(super) fn survey() -> AppResult<()> {
    let counts = collect().inspect_err(|_| {
        println!(r#"{{"scope":"shell_services","status":"incomplete","commands":0}}"#);
    })?;
    let complete = counts.natural == 5 && counts.paired == 5 && counts.rejected == 0;
    let status = if complete {
        "measured"
    } else {
        "partial_unavailable"
    };
    println!(
        r#"{{"scope":"shell_services","status":"{status}","natural_popups":{},"explicit_popups":{},"rejected_phases":{},"commands":0,"fixture":"same_members_ids_and_bytes","view_and_owner":"destroyed","pixel_capture":false}}"#,
        counts.natural, counts.paired, counts.rejected
    );
    if !complete {
        return Err("菜单服务对照不完整：站点不可用或服务身份未通过".into());
    }
    Ok(())
}
