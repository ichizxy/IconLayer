//! Collection never enters the Shell command or file-operation path. Rule
//! drafts and preview plans live only for the captured catalog/board epoch.
use super::*;
use crate::{
    model::{LayoutItem, ObjectKey},
    settings::collection::{self, Draft},
    shelf::{TabId, collect::Plan},
};
use desktop_settings::collection::{Rules, Target};
use std::collections::BTreeSet;
use windows::Win32::System::{Com::CoCreateGuid, SystemInformation::GetSystemTimeAsFileTime};

const STALE: &str = "桌面或规则已改变，请重新预览";

fn time() -> u64 {
    let now = unsafe { GetSystemTimeAsFileTime() };
    (u64::from(now.dwHighDateTime) << 32) | u64::from(now.dwLowDateTime)
}

fn plan(
    ws: &Workspace,
    items: &[LayoutItem],
    rules: &Rules,
    only: Option<&BTreeSet<ObjectKey>>,
    now: u64,
) -> Plan {
    ws.plan_collection(items, only, |item| {
        let ext = if item.kind == "1" {
            None
        } else {
            Some(item.kind.strip_prefix('2')?)
        };
        let t = rules.first(&item.name, ext, item.size, item.modified, now)?;
        Some((t.panel, t.tab, t.binding))
    })
}

fn pages(ws: &mut Workspace) -> AppResult<Vec<(Target, String)>> {
    let mut pages = Vec::new();
    for p in &mut ws.panels {
        let many = p.tabs.len() > 1;
        let title = p.tabs[0].name.clone();
        for t in &mut p.tabs {
            if t.browse.root.is_some() {
                continue;
            }
            if t.binding == 0 {
                t.binding = unsafe { CoCreateGuid() }.map_err(error)?.to_u128();
            }
            let label = if many && title != t.name {
                format!("{}  /  {}", title, t.name)
            } else {
                t.name.clone()
            };
            pages.push((
                Target {
                    panel: p.id,
                    tab: t.id,
                    binding: t.binding,
                },
                label,
            ));
        }
    }
    pages.sort_by_key(|(t, _)| (t.panel, t.tab));
    let mut names = std::collections::HashMap::new();
    for (_, name) in &pages {
        *names.entry(name.clone()).or_insert(0) += 1;
    }
    for (target, name) in &mut pages {
        if names[name] > 1 {
            name.push_str(&format!("  ·  #{}", target.tab));
        }
    }
    Ok(pages)
}

impl State {
    /// Called only after a successful install. Mapping is new -> prior; a
    /// rename, reflow, unchanged F5 or reconnected origin isn't an arrival.
    pub(in crate::window) fn queue_arrivals(&mut self, mapping: &[Option<usize>], accept: bool) {
        let Some(Ok(session)) = &mut self.shelf else {
            return;
        };
        if !accept {
            session.reset_arrivals();
            return;
        }
        let old = std::mem::take(&mut session.pending);
        for (i, (item, prior)) in self.desktop.layout_items().iter().zip(mapping).enumerate() {
            if let Some(key) = &item.key
                && !key.leaf.is_empty()
                && (prior.is_none() || old.contains(key))
                && self.desktop.board.owner(i).is_none()
            {
                session.pending.insert(key.clone());
            }
        }
    }
}

impl Surface {
    pub(super) fn organize(&self, ctx: Context, tab: TabId) -> HostResult<()> {
        let (mut proposed, items, names) = {
            let s = self.state.borrow();
            (
                s.desktop.board.workspace().clone(),
                s.desktop.layout_items().to_vec(),
                s.items().to_vec(),
            )
        };
        let prefs = self.settings.current();
        let original = prefs.collection;
        let pages = pages(&mut proposed)?;
        let active = pages.iter().find(|(t, _)| t.tab == tab).ok_or(STALE)?.0;
        let now = time();
        let preview = |rules: &Rules, reset: bool| {
            if reset {
                let mut cleared = proposed.clone();
                cleared.clear_exemptions();
                plan(&cleared, &items, rules, None, now)
            } else {
                plan(&proposed, &items, rules, None, now)
            }
        };
        let view = collection::Snapshot {
            design: prefs.mode.design(),
            pages,
            active,
            exemptions: proposed.exemptions(),
            names: &names,
            preview: &preview,
        };
        let Some(draft) = self.with_editor::<_, String>(|| {
            collection::edit(self.dialog_owner(), view, original.clone())
        })?
        else {
            return Ok(());
        };
        self.accept_collection(ctx, &original, proposed, draft, now)
    }

    fn accept_collection(
        &self,
        ctx: Context,
        original: &Rules,
        mut proposed: Workspace,
        draft: Draft,
        now: u64,
    ) -> HostResult<()> {
        self.check_shelf(ctx)?;
        let Draft {
            rules,
            reset,
            apply,
        } = draft;
        rules.validate()?;
        // Persist only newly referenced page identities. A deleted page with
        // the same title or numeric id must not acquire an old rule.
        let before = self.state.borrow().desktop.board.workspace().clone();
        for panel in &mut proposed.panels {
            for tab in &mut panel.tabs {
                if !rules.rows.iter().any(|r| r.target.binding == tab.binding) {
                    tab.binding = before
                        .panel(panel.id)
                        .and_then(|p| p.tabs.iter().find(|t| t.id == tab.id))
                        .ok_or(STALE)?
                        .binding;
                }
            }
        }
        if rules.rows.iter().any(|r| {
            r.enabled
                && !proposed.panel(r.target.panel).is_some_and(|p| {
                    p.tabs.iter().any(|t| {
                        t.id == r.target.tab
                            && t.binding == r.target.binding
                            && t.browse.root.is_none()
                    })
                })
        }) {
            return Err(STALE.into());
        }
        let baseline = proposed.clone();
        if reset {
            proposed.clear_exemptions();
        }
        if apply.is_some() || rules.automatic && original != &rules {
            // The modal loop can suppress scans. Re-enumerate outside the
            // model borrow and reject the whole preview on any difference.
            let mut source = self.state.borrow().source().clone();
            let rows = source.read();
            self.check_shelf(ctx)?;
            let s = self.state.borrow();
            if source.incomplete()
                || source.origin_changed(s.source())
                || source.transition(false, s.listing(), rows).is_some()
            {
                return Err(STALE.into());
            }
            if let Some(expected) = apply {
                let items = s.desktop.layout_items();
                let verified = plan(&proposed, items, &rules, None, now);
                if verified != expected {
                    return Err(STALE.into());
                }
                let targets = verified.indices().map(|id| s.bind(id)).collect::<Vec<_>>();
                proposed = proposed.collected(items, &verified)?;
                drop(s);
                for item in targets {
                    item.validate()?;
                }
            }
        }
        self.check_shelf(ctx)?;
        let previous = self.settings.current();
        if previous.collection != *original {
            return Err(STALE.into());
        }
        let changed = previous.collection != rules;
        if changed {
            let mut next = previous.clone();
            next.collection = rules;
            self.settings.commit(next)?;
        }
        let mut s = self.state.borrow_mut();
        let shelf = session(&mut s.shelf)?;
        let save = if proposed != baseline {
            shelf.commit(&baseline, &proposed)
        } else if proposed != before {
            shelf.store.save(&proposed)
        } else {
            Ok(())
        };
        if let Err(e) = save {
            if changed {
                self.settings.commit(previous)?;
            }
            return Err(e.into());
        }
        if changed {
            shelf.reset_arrivals();
        }
        if before != proposed {
            s.desktop.set_workspace(proposed);
        }
        drop(s);
        self.redraw();
        self.sync_access();
        Ok(())
    }

    pub(in crate::window) fn collect_arrivals(&self) {
        if !self.activity.ready()
            || self.controller.active()
            || self.pending_rename.borrow().is_some()
            || self.activity.display_pending()
        {
            return;
        }
        {
            let s = self.state.borrow();
            if !matches!(&s.shelf,Some(Ok(session)) if !session.pending.is_empty())
                || s.mouse().held()
                || s.desktop.board.capturing()
                || s.suspended
                || s.settings_open
                || s.rescan_pending()
                || s.source().incomplete()
            {
                return;
            }
        }
        self.perform(Mode::Shelf, || self.commit_arrivals());
    }

    fn commit_arrivals(&self) -> HostResult<()> {
        let ctx = self.shelf_context();
        self.check_shelf(ctx)?;
        let rules = self.settings.current().collection;
        let mut s = self.state.borrow_mut();
        let State { desktop, shelf, .. } = &mut *s;
        let shelf = session(shelf)?;
        let pending = std::mem::take(&mut shelf.pending);
        if !rules.automatic {
            return Ok(());
        }
        let before = desktop.board.workspace();
        let items = desktop.layout_items();
        let batch = plan(before, items, &rules, Some(&pending), time());
        if batch.groups.is_empty() {
            return Ok(());
        }
        let next = before.collected(items, &batch)?;
        let targets = batch.indices().map(|i| s.bind(i)).collect::<Vec<_>>();
        drop(s);
        for item in targets {
            item.validate()?;
        }
        self.check_shelf(ctx)?;
        if self.settings.current().collection != rules {
            return Err(STALE.into());
        }
        let mut s = self.state.borrow_mut();
        let State { desktop, shelf, .. } = &mut *s;
        let shelf = session(shelf)?;
        shelf.journal.commit_arrivals(
            desktop.board.workspace(),
            &next,
            desktop.layout_items(),
            &batch,
            |ws| shelf.store.save(ws),
        )?;
        desktop.set_workspace(next);
        drop(s);
        self.sync_access();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_settings::collection::{Kind, Rule};
    use std::fs;

    #[test]
    fn confirmed_batch_new_arrivals_undo_and_reopen_use_only_logical_members() -> AppResult<()> {
        crate::check::menus::process::private_test(|| {
            let root = crate::fixture::fresh_dir("sync-auto-collection")?;
            let primary = root.join("private");
            let public = root.join("public");
            fs::create_dir(&primary).unwrap();
            fs::create_dir(&public).unwrap();
            let a = primary.join("a.txt");
            let b = public.join("b.txt");
            fs::write(&a, b"first").unwrap();
            fs::write(&b, b"second").unwrap();
            let mut app = Window::isolated_roots(&primary, &public, vec![])?;
            app.0.settings = crate::settings::Session::fixture(root.clone());
            let mut ws = Workspace::default();
            ws.create(
                Shape::Columns,
                "文档",
                crate::shelf::Placement {
                    screen: "main".into(),
                    x: 400,
                    y: 40,
                    width: 360,
                    height: 250,
                },
            )?;
            app.state
                .borrow_mut()
                .install_test_shelf(&root, ws.clone(), false)?;
            let page = pages(&mut ws)?[0].0;
            let mut rule = Rule::new(page);
            rule.kind = Kind::Document;
            let rules = Rules {
                automatic: true,
                rows: vec![rule],
            };
            let at = time();
            let batch = plan(
                &ws,
                app.state.borrow().desktop.layout_items(),
                &rules,
                None,
                at,
            );
            assert_eq!(batch.indices().count(), 2);
            let draft = || Draft {
                rules: rules.clone(),
                apply: Some(batch.clone()),
                reset: false,
            };
            let old = app.shelf_context();
            fs::write(&a, b"replaced").unwrap();
            assert!(
                app.accept_collection(old, &Rules::default(), ws.clone(), draft(), at)
                    .is_err()
            );
            assert_eq!(app.settings.current().collection, Rules::default());
            app.rescan(true)?;
            assert!(
                app.accept_collection(old, &Rules::default(), ws.clone(), draft(), at)
                    .is_err()
            );
            let batch = plan(
                &ws,
                app.state.borrow().desktop.layout_items(),
                &rules,
                None,
                at,
            );
            let draft = || Draft {
                rules: rules.clone(),
                apply: Some(batch.clone()),
                reset: false,
            };
            let lock = root.join("IconLayer/shelf.lock");
            fs::create_dir_all(lock.parent().unwrap()).unwrap();
            fs::write(&lock, b"busy").unwrap();
            assert!(
                app.accept_collection(
                    app.shelf_context(),
                    &Rules::default(),
                    ws.clone(),
                    draft(),
                    at
                )
                .is_err()
            );
            assert_eq!(app.settings.current().collection, Rules::default());
            assert_eq!(app.state.borrow().desktop.board.owner(0), None);
            fs::remove_file(&lock).unwrap();
            app.accept_collection(app.shelf_context(), &Rules::default(), ws, draft(), at)?;
            let members = || {
                let s = app.state.borrow();
                s.items()
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| s.desktop.board.owner(*i) == Some(page.tab))
                    .count()
            };
            let run = |c| app.run_shelf_command(app.shelf_context(), c, &[], POINT::default());
            assert_eq!(members(), 2);
            run(Command::Undo)?;
            assert_eq!(members(), 0);
            app.rescan(true)?;
            app.collect_arrivals();
            assert_eq!(members(), 0);
            run(Command::Redo)?;
            assert_eq!(members(), 2);
            let incoming = primary.join("new.txt");
            fs::write(&incoming, b"new").unwrap();
            app.rescan_after(None)?;
            app.activity.perform(
                Mode::Menu,
                || -> AppResult<()> {
                    app.collect_arrivals();
                    assert_eq!(members(), 2);
                    Ok(())
                },
                |_, _| unreachable!(),
            );
            app.heartbeat()?;
            assert_eq!(members(), 3);
            run(Command::Undo)?;
            assert_eq!(members(), 2);
            let persisted = Store::isolated(&root)?.record().cloned().unwrap();
            let saved = crate::settings::Session::fixture(root.clone())
                .current()
                .collection;
            assert_eq!(saved, rules);
            assert!(
                plan(
                    &persisted,
                    app.state.borrow().desktop.layout_items(),
                    &rules,
                    None,
                    at
                )
                .groups
                .is_empty()
            );
            let renamed = primary.join("renamed.txt");
            fs::rename(&incoming, &renamed).unwrap();
            app.rescan_after(None)?;
            app.collect_arrivals();
            assert_eq!(members(), 2);
            for (path, bytes) in [(a, "replaced"), (b, "second"), (renamed, "new")] {
                assert_eq!(fs::read(path).unwrap(), bytes.as_bytes());
            }
            app.check_error()
        })
    }
}
