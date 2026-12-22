//! Automatic reads own no window or model pointers. A forced read always
//! wins; only the UI thread can install a completed automatic read.
use super::*;
use icon_kernel::refresh::{Action, Hint, Kind, Policy, Readers, Request, Snapshot, Ticket};
use std::{cell::OnceCell, sync::Arc, thread};

pub(super) struct Read {
    pub source: Source,
    pub rows: Vec<Entry>,
    pub watch: Option<snapshot::PreparedWatch>,
}

struct Pending {
    task: thread::JoinHandle<AppResult<(Option<Read>, Duration)>>,
    ticket: Ticket,
}

impl Pending {
    fn join(self, timed: bool) -> AppResult<(Ticket, Option<Read>)> {
        let (read, elapsed) = self.task.join().map_err(|_| "目录读取线程异常")??;
        if timed {
            super::metrics::scanned(self.ticket.scheduled, elapsed);
        }
        Ok((self.ticket, read))
    }
}

#[derive(Default)]
pub(super) struct Refresh {
    baseline: OnceCell<Arc<[Entry]>>,
    pending: Option<Pending>,
    retired: Vec<Pending>,
    policy: Policy,
}

impl State {
    pub(super) fn schedule(&mut self) {
        self.notify(Hint::Changed);
    }

    pub(super) fn notify(&mut self, hint: Hint) {
        self.refresh
            .policy
            .schedule(self.refresh_epoch.elapsed(), hint);
    }

    pub fn rescan_pending(&self) -> bool {
        self.refresh.policy.queued() || self.refresh.pending.is_some()
    }

    fn snapshot(&self, blocked: bool) -> Snapshot {
        Snapshot {
            now: self.refresh_epoch.elapsed(),
            revision: self.revision,
            generation: self.generation(),
            blocked: blocked || self.mouse().held(),
        }
    }

    pub(super) fn rescan_due(&self, healthy: bool) -> bool {
        self.refresh
            .policy
            .due(self.snapshot(false), healthy, self.refresh.readers())
    }

    pub(super) fn accept_read(&mut self, ticket: Ticket, blocked: bool) -> bool {
        self.refresh.policy.install(ticket, self.snapshot(blocked))
    }

    fn begin_read(&mut self, ticket: Ticket) -> AppResult<()> {
        debug_assert!(self.refresh.pending.is_none());
        let mut source = self.source().clone();
        let started = Instant::now();
        let comparison = match ticket.kind {
            Kind::Automatic { recent_hint } => {
                let baseline = self
                    .refresh
                    .baseline
                    .get_or_init(|| self.listing().baseline());
                Some((baseline.clone(), recent_hint))
            }
            Kind::Retry => None,
            Kind::Refresh | Kind::Check => unreachable!("forced reads run synchronously"),
        };
        let isolated = crate::session::isolated();
        let task = thread::Builder::new()
            .name("catalog-read".into())
            .spawn(move || {
                if isolated {
                    crate::session::isolate();
                }
                #[cfg(test)]
                assert_eq!(crate::session::isolated(), isolated);
                let _apartment = source.layer.then(shell::Apartment::enter).transpose()?;
                let (rows, rebind) = if let Some((baseline, recent_hint)) = comparison {
                    let Some(result) = source.poll(&baseline, recent_hint) else {
                        return Ok((None, started.elapsed()));
                    };
                    result
                } else {
                    // Rebuild even an unchanged catalog so installation can
                    // rebind failed origins and replace missing watchers.
                    (source.read(), true)
                };
                let watch = if rebind {
                    // Isolated sweeps normally need no COM. A watcher repair
                    // parses the fixture PIDLs on this worker too.
                    let _sta = (!source.layer).then(shell::Apartment::enter).transpose()?;
                    Some(snapshot::PreparedWatch::prepare(&source))
                } else {
                    None
                };
                Ok((
                    Some(Read {
                        source,
                        rows,
                        watch,
                    }),
                    started.elapsed(),
                ))
            })
            .map_err(|e| e.to_string())?;
        self.refresh.policy.started();
        self.refresh.pending = Some(Pending { task, ticket });
        Ok(())
    }
}

impl Refresh {
    fn readers(&self) -> Readers {
        Readers {
            finished: self.pending.as_ref().map(|p| p.task.is_finished()),
            retiring: self
                .retired
                .iter()
                .filter(|p| !p.task.is_finished())
                .count(),
        }
    }

    pub(super) fn relisted(&mut self) {
        self.baseline.take();
    }

    fn reap(&mut self, timed: bool) {
        for old in self.retired.extract_if(.., |p| p.task.is_finished()) {
            // Neither stale rows nor an obsolete read error may undo F5.
            let _ = old.join(timed);
        }
    }

    // Only after the window has been revoked, outside any model borrow.
    pub(super) fn finish(self) -> AppResult<()> {
        let scans = self.pending.into_iter().chain(self.retired);
        shell::shutdown::CATALOG.finish_all(scans.map(|scan| scan.task))
    }
}

impl Surface {
    pub(super) fn healthy(&self, source: &Source) -> bool {
        !source.incomplete()
            && self
                .watch
                .borrow()
                .as_ref()
                .is_some_and(|w| !w.incomplete(source))
    }

    pub(super) fn rescan(&self, force: bool) -> HostResult<()> {
        self.read_catalog(
            if force {
                Request::Refresh
            } else {
                Request::Poll
            },
            None,
        )
    }

    pub(super) fn rescan_after(
        &self,
        outcome: Option<&crate::operations::Outcome>,
    ) -> HostResult<()> {
        self.read_catalog(Request::Check, outcome)
    }

    fn read_catalog(
        &self,
        request: Request,
        outcome: Option<&crate::operations::Outcome>,
    ) -> HostResult<()> {
        if self.activity.closed() {
            return Ok(());
        }
        let mut s = self.state.borrow_mut();
        let current = s.snapshot(self.controller.active());
        let healthy = self.healthy(s.source());
        let timed = s.layered && !s.source().layer;
        let readers = s.refresh.readers();
        let ticket = match s.refresh.policy.plan(current, healthy, readers, request) {
            Action::Wait => return Ok(()),
            Action::Collect => {
                s.refresh.reap(timed);
                let (ticket, read) = s.refresh.pending.take().unwrap().join(timed)?;
                if !s
                    .refresh
                    .policy
                    .completed(&ticket, current, healthy, read.is_none())
                {
                    return Ok(());
                }
                if let Some(read) = read {
                    drop(s);
                    return self.install_read(read, ticket, None);
                }
                let baseline = s.refresh.baseline.get().unwrap().clone();
                drop(s);
                self.files.observe_history(&baseline);
                self.state.borrow_mut().images.rescan_bin(false);
                return Ok(());
            }
            Action::Start(ticket) => ticket,
        };
        // A new read supersedes even a completed worker awaiting collection.
        // Never join a running Shell STA from a message callback.
        if let Some(old) = s.refresh.pending.take() {
            s.refresh.retired.push(old);
        }
        s.refresh.reap(timed);
        if !ticket.forced() {
            return Ok(s.begin_read(ticket)?);
        }
        let mut source = s.source().clone();
        s.refresh.policy.started();
        let started = Instant::now();
        drop(s);
        let rows = source.read();
        if timed {
            super::metrics::scanned(ticket.scheduled, started.elapsed());
        }
        self.install_read(
            Read {
                source,
                rows,
                watch: None,
            },
            ticket,
            outcome,
        )
    }
}

#[cfg(test)]
fn forced_read(app: &Window) -> (Read, Ticket) {
    let (mut source, ticket) = {
        let mut s = app.state.borrow_mut();
        let current = s.snapshot(false);
        let readers = s.refresh.readers();
        let Action::Start(ticket) = s
            .refresh
            .policy
            .plan(current, true, readers, Request::Refresh)
        else {
            panic!("expected a forced refresh");
        };
        s.refresh.policy.started();
        (s.source().clone(), ticket)
    };
    let rows = source.read();
    (
        Read {
            source,
            rows,
            watch: None,
        },
        ticket,
    )
}

#[cfg(test)]
pub(super) fn reverse_relist(app: &Window) -> AppResult<()> {
    // Previous::merge restores prior order. Install a changed parsing name
    // through the real ticket path so the reversed read must then relist.
    let first = app.state.borrow().items()[0].source.clone();
    let (mut stale, ticket) = forced_read(app);
    stale
        .rows
        .iter_mut()
        .find(|r| r.item.source == first)
        .unwrap()
        .parsing
        .push("-stale");
    app.install_read(stale, ticket, None)?;
    let (
        Read {
            source,
            mut rows,
            watch,
        },
        ticket,
    ) = forced_read(app);
    let (generation, parsing) = {
        let s = app.state.borrow();
        assert_eq!(rows.len(), s.items().len());
        assert!(rows.len() >= 2);
        rows.sort_by_key(|row| {
            std::cmp::Reverse(
                s.items()
                    .iter()
                    .position(|i| i.source == row.item.source)
                    .unwrap(),
            )
        });
        assert!(
            rows.iter()
                .rev()
                .zip(s.items())
                .all(|(r, i)| r.item.source == i.source)
        );
        let parsing = rows.last().unwrap().parsing.clone();
        assert!(s.listing().entry(0).parsing != parsing);
        (s.generation(), parsing)
    };
    app.install_read(
        Read {
            source,
            rows,
            watch,
        },
        ticket,
        None,
    )?;
    let s = app.state.borrow();
    assert_eq!(s.generation(), generation.wrapping_add(1));
    assert!(s.listing().entry(0).parsing == parsing);
    Ok(())
}

#[cfg(test)]
fn queue_due(state: &mut State) {
    state.schedule();
    // Advance just the catalog clock past coalescing without stalling the STA.
    state.refresh_epoch -= Duration::from_secs(1);
}

#[cfg(test)]
fn start_worker(app: &Window) -> AppResult<()> {
    queue_due(&mut app.state.borrow_mut());
    app.rescan(false)?;
    assert!(app.state.borrow().refresh.pending.is_some());
    Ok(())
}

#[cfg(test)]
fn wait_until_due(app: &Window) {
    let start = Instant::now();
    while !app.state.borrow().rescan_due(true) {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn watch_loss_retries_in_a_worker_and_installs_even_an_unchanged_read() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        let dir = crate::fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        std::fs::create_dir(&primary).unwrap();
        std::fs::create_dir(&public).unwrap();
        let app = Window::isolated_roots(&primary, &public, vec![])?;
        app.check_drop_watch()?;
        start_worker(&app)?;
        wait_until_due(&app);
        app.invalidate_operation();
        app.rescan(false)?;
        assert!(!app.check_watch_ready());
        start_worker(&app)?;
        wait_until_due(&app);
        assert_eq!(
            app.state
                .borrow()
                .refresh
                .pending
                .as_ref()
                .unwrap()
                .ticket
                .kind,
            Kind::Retry
        );
        assert!(!app.check_watch_ready());
        std::fs::write(public.join("later.txt"), b"later").unwrap();
        app.rescan(false)?;
        assert!(app.check_watch_ready());
        assert!(app.state.borrow().items().is_empty());
        // The worker armed the native event before the UI attached its
        // Shell notifications. A fresh synchronous watcher would miss this.
        let start = Instant::now();
        while !app.watch.borrow_mut().as_mut().unwrap().changed() {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        queue_due(&mut app.state.borrow_mut());
        assert!(app.state.borrow().rescan_pending());
        app.rescan(false)?;
        wait_until_due(&app);
        app.rescan(false)?;
        assert_eq!(app.state.borrow().items().len(), 1);
        Ok(())
    })
}

#[test]
fn unchanged_f5_keeps_the_baseline_and_relisting_rebinds_every_row() -> AppResult<()> {
    crate::check::menus::private(|| {
        use std::fs;
        let dir = crate::fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        fs::create_dir(&primary).unwrap();
        fs::create_dir(&public).unwrap();
        let first = primary.join("first.txt");
        let moved = primary.join("moved.txt");
        fs::write(&first, b"first").unwrap();
        fs::write(public.join("other.txt"), b"other").unwrap();
        let app = Window::isolated_roots(&primary, &public, vec![])?;
        let sweep = || -> AppResult<_> {
            start_worker(&app)?;
            wait_until_due(&app);
            app.rescan(false)?;
            let s = app.state.borrow();
            let rows = s.refresh.baseline.get().unwrap().clone();
            assert_eq!(rows.len(), s.items().len());
            for (id, row) in rows.iter().enumerate() {
                let bound = s.bind(id);
                assert!(row.item == s.items()[id]);
                assert_eq!(row.item.source, bound.source);
                assert_eq!(row.version, bound.version);
                assert_eq!(row.parsing, bound.source);
                bound.validate()?;
            }
            Ok((s.generation(), rows))
        };
        let (generation, initial) = sweep()?;
        assert_eq!(initial.len(), 2);
        app.rescan(true)?;
        let (same, reused) = sweep()?;
        assert_eq!(generation, same);
        assert!(Arc::ptr_eq(&initial, &reused));
        fs::rename(&first, &moved).unwrap();
        fs::write(&first, b"replacement").unwrap();
        app.rescan(true)?;
        assert!(app.state.borrow().refresh.baseline.get().is_none());
        let (next, current) = sweep()?;
        assert_eq!(next, generation.wrapping_add(1));
        assert_eq!(current.len(), 3);
        let old = initial.iter().find(|r| r.item.source == first).unwrap();
        let moved = current.iter().find(|r| r.item.source == moved).unwrap();
        let new = current.iter().find(|r| r.item.source == first).unwrap();
        assert!(old.version.unwrap().same_file(&moved.version.unwrap()));
        assert!(!old.version.unwrap().same_file(&new.version.unwrap()));
        Ok(())
    })
}

#[test]
fn install_rechecks_revision_and_generation_after_reentry() -> AppResult<()> {
    crate::check::menus::private(|| {
        use std::fs;
        let dir = crate::fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        fs::create_dir(&primary).unwrap();
        fs::create_dir(&public).unwrap();
        let app = Window::isolated_roots(&primary, &public, vec![])?;
        let before = app.state.borrow().generation();
        fs::write(primary.join("added.txt"), b"added").unwrap();
        let (read, ticket) = forced_read(&app);
        app.invalidate_operation();
        app.install_read(read, ticket, None)?;
        {
            let s = app.state.borrow();
            assert_eq!(s.generation(), before);
            assert!(s.items().is_empty() && s.rescan_pending());
        }
        let (read, ticket) = forced_read(&app);
        fs::write(public.join("later.txt"), b"later").unwrap();
        app.rescan(true)?;
        app.install_read(read, ticket, None)?;
        let s = app.state.borrow();
        assert_eq!(s.generation(), before.wrapping_add(1));
        assert_eq!(s.items().len(), 2);
        assert!(s.rescan_pending());
        Ok(())
    })
}

#[test]
fn notifications_during_every_read_allow_progress_and_queue_the_next_read() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        use std::fs;
        let dir = crate::fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        fs::create_dir(&primary).unwrap();
        fs::create_dir(&public).unwrap();
        let busy = primary.join("busy.txt");
        let added = primary.join("added.txt");
        fs::write(&busy, b"0").unwrap();
        let app = Window::isolated_roots(&primary, &public, vec![])?;
        fs::write(&added, b"new").unwrap();
        for len in 1..=3 {
            let version = snapshot::stamp(busy.as_os_str()).unwrap();
            start_worker(&app)?;
            wait_until_due(&app);
            // A timer first checks Watch::changed, then consumes the read.
            // Make every completion coincide with a distinct later write.
            fs::write(&busy, vec![0u8; len + 1]).unwrap();
            app.state.borrow_mut().schedule();
            app.rescan(false)?;
            let s = app.state.borrow();
            assert!(s.items().iter().any(|item| item.source == added));
            let index = s
                .items()
                .iter()
                .position(|item| item.source == busy)
                .unwrap();
            assert_eq!(s.listing().version(index), Some(version));
            assert!(s.refresh.policy.queued());
        }
        start_worker(&app)?;
        wait_until_due(&app);
        app.rescan(false)?;
        let s = app.state.borrow();
        let index = s
            .items()
            .iter()
            .position(|item| item.source == busy)
            .unwrap();
        assert_eq!(
            s.listing().version(index),
            snapshot::stamp(busy.as_os_str())
        );
        assert!(!s.rescan_pending());
        Ok(())
    })
}

#[test]
fn f5_supersedes_a_completed_automatic_read_waiting_for_the_ui() -> AppResult<()> {
    crate::check::menus::private(|| {
        use std::fs;
        let dir = crate::fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        fs::create_dir(&primary).unwrap();
        fs::create_dir(&public).unwrap();
        let first = primary.join("first.txt");
        let second = primary.join("second.txt");
        let latest = primary.join("latest.txt");
        fs::write(&first, b"first").unwrap();
        let app = Window::isolated_roots(&primary, &public, vec![])?;
        fs::rename(first, &second).unwrap();
        start_worker(&app)?;
        wait_until_due(&app);
        fs::rename(second, &latest).unwrap();
        app.rescan(true)?;
        let generation = app.state.borrow().generation();
        app.rescan(false)?;
        let s = app.state.borrow();
        assert_eq!(s.generation(), generation);
        assert_eq!(s.items().len(), 1);
        assert_eq!(s.items()[0].source, latest.as_os_str());
        assert!(s.refresh.pending.is_none());
        assert!(s.refresh.retired.is_empty());
        Ok(())
    })
}

#[test]
fn worker_errors_surface_only_while_the_read_is_current() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        let dir = crate::fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        std::fs::create_dir(&primary).unwrap();
        std::fs::create_dir(&public).unwrap();
        let app = Window::isolated_roots(&primary, &public, vec![])?;
        let fail_worker = || -> AppResult<()> {
            start_worker(&app)?;
            wait_until_due(&app);
            let scan = app.state.borrow_mut().refresh.pending.take().unwrap();
            scan.task.join().unwrap()?;
            let task = thread::spawn(|| Err("worker failed".into()));
            app.state.borrow_mut().refresh.pending = Some(Pending { task, ..scan });
            wait_until_due(&app);
            Ok(())
        };
        fail_worker()?;
        assert_eq!(app.rescan(false).unwrap_err().message(), "worker failed");
        fail_worker()?;
        app.rescan(true)?;
        assert!(!app.state.borrow().rescan_pending());
        Ok(())
    })
}

#[test]
fn stalled_reads_after_f5_allow_one_replacement_and_are_owned_until_close() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        use std::{fs, sync::mpsc};
        let dir = crate::fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        fs::create_dir(&primary).unwrap();
        fs::create_dir(&public).unwrap();
        let file = primary.join("busy.txt");
        fs::write(&file, b"first").unwrap();
        let app = Window::isolated_roots(&primary, &public, vec![])?;
        let state = app.state.clone();
        let stall = || -> AppResult<_> {
            start_worker(&app)?;
            wait_until_due(&app);
            let mut s = state.borrow_mut();
            let scan = s.refresh.pending.take().unwrap();
            let result = scan.task.join().unwrap();
            let (release, held) = mpsc::channel::<()>();
            let task = thread::spawn(move || {
                held.recv_timeout(Duration::from_secs(5)).unwrap();
                result
            });
            s.refresh.pending = Some(Pending { task, ..scan });
            Ok(release)
        };

        fs::write(&file, b"old read").unwrap();
        let first = stall()?;
        fs::write(&file, b"forced").unwrap();
        app.rescan(true)?;
        assert!(!state.borrow().rescan_pending());
        fs::write(&file, b"after F5").unwrap();
        queue_due(&mut state.borrow_mut());
        assert!(state.borrow().rescan_due(true));
        app.rescan(false)?;
        wait_until_due(&app);
        app.rescan(false)?;
        assert_eq!(
            state.borrow().listing().version(0),
            snapshot::stamp(file.as_os_str())
        );

        // A second stuck call cannot create an unbounded chain of readers.
        let second = stall()?;
        app.rescan(true)?;
        fs::write(&file, b"latest").unwrap();
        queue_due(&mut state.borrow_mut());
        assert!(!state.borrow().rescan_due(true));
        first.send(()).unwrap();
        wait_until_due(&app);
        app.rescan(false)?;
        wait_until_due(&app);
        app.rescan(false)?;
        assert_eq!(
            state.borrow().listing().version(0),
            snapshot::stamp(file.as_os_str())
        );
        start_worker(&app)?;
        second.send(()).unwrap();
        drop(app);
        let s = state.borrow();
        assert!(s.refresh.pending.is_none() && s.refresh.retired.is_empty());
        Ok(())
    })
}
