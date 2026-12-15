//! Automatic reads own no window or model pointers. A forced read always
//! wins; only the UI thread can install a completed automatic read.
use super::*;
use std::{sync::Arc, thread};

const RETRY: Duration = Duration::from_millis(900);
// Start-to-start, leaving time for two timer ticks and the thumbnail update
// within the 3250 ms external-link synchronization budget.
const SWEEP: Duration = Duration::from_millis(2850);
// Only one result can be installed. Allow one replacement if a forced
// refresh has invalidated a worker still inside a Shell or filesystem call.
const MAX_READERS: usize = 2;

pub(super) struct Read {
    pub source: Source,
    pub rows: Vec<Entry>,
    pub revision: u64,
    pub started: Instant,
}

struct Pending {
    task: thread::JoinHandle<AppResult<(Option<Read>, Duration)>>,
    revision: u64,
    generation: u64,
    started: Instant,
    scheduled: bool,
    recent_hint: bool,
}

impl Pending {
    fn join(self, timed: bool) -> AppResult<Option<Read>> {
        let (read, elapsed) = self.task.join().map_err(|_| "目录读取线程异常")??;
        if timed {
            crate::check::perf::scanned(self.scheduled, elapsed);
        }
        Ok(read)
    }
}

#[derive(Default)]
pub(super) struct Refresh {
    baseline: Option<Arc<[Entry]>>,
    pending: Option<Pending>,
    retired: Vec<Pending>,
    shell_only: bool,
}

impl State {
    pub(super) fn schedule(&mut self) {
        self.refresh.shell_only = false;
        self.rescan_at
            .get_or_insert_with(|| Instant::now() + Duration::from_millis(150));
    }

    pub fn rescan_pending(&self) -> bool {
        self.rescan_at.is_some() || self.refresh.pending.is_some()
    }

    pub(super) fn schedule_shell(&mut self) {
        if self.rescan_at.is_none() {
            self.schedule();
            self.refresh.shell_only = true;
        }
    }

    pub(super) fn rescan_due(&self, healthy: bool) -> bool {
        if let Some(scan) = &self.refresh.pending {
            return self.refresh_requested || scan.task.is_finished();
        }
        let due = self.rescan_at.is_some_and(|at| Instant::now() >= at)
            || self.last_scan.elapsed() >= if healthy { SWEEP } else { RETRY };
        due && (!healthy
            || self.refresh_requested
            || self.refresh.retired.len() < MAX_READERS
            || self.refresh.retired.iter().any(|p| p.task.is_finished()))
    }

    fn scan_started(&mut self) -> bool {
        self.refresh.shell_only = false;
        self.rescan_at.take().is_some()
    }

    fn begin_read(&mut self) -> AppResult<()> {
        debug_assert!(self.refresh.pending.is_none() && self.refresh.retired.len() < MAX_READERS);
        let mut source = self.source.clone();
        let revision = self.revision;
        let started = Instant::now();
        let recent_hint = self.refresh.shell_only && self.last_scan.elapsed() < RETRY;
        let baseline = self
            .refresh
            .baseline
            .get_or_insert_with(|| {
                self.items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| Entry {
                        item: item.clone(),
                        version: self.stamps[i],
                        parsing: self.parsing[i].clone(),
                    })
                    .collect()
            })
            .clone();
        let isolated = crate::check::isolated();
        let task = thread::Builder::new()
            .name("catalog-read".into())
            .spawn(move || {
                if isolated {
                    crate::check::isolate();
                }
                let _apartment = source.layer.then(shell::Apartment::enter).transpose()?;
                let read = if source.unchanged(&baseline, recent_hint) {
                    None
                } else {
                    let previous = baseline
                        .iter()
                        .filter_map(|r| r.version.map(|v| (r.item.source.clone(), v)))
                        .collect();
                    let rows = source.reconcile(&previous);
                    Some(Read {
                        source,
                        rows,
                        started,
                        revision,
                    })
                };
                Ok((read, started.elapsed()))
            })
            .map_err(|e| e.to_string())?;
        self.refresh.pending = Some(Pending {
            task,
            started,
            revision,
            generation: self.generation,
            scheduled: self.scan_started(),
            recent_hint,
        });
        Ok(())
    }
}

impl Refresh {
    pub(super) fn relisted(&mut self) {
        self.baseline = None;
    }

    fn reap(&mut self, timed: bool) {
        for old in self.retired.extract_if(.., |p| p.task.is_finished()) {
            // Neither stale rows nor an obsolete read error may undo F5.
            let _ = old.join(timed);
        }
    }

    // Only after the window has been revoked, outside any model borrow.
    // As for images, pump COM while the STA exits, with one shared deadline.
    pub(super) fn finish(self) -> AppResult<()> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::System::Com::CoWaitForMultipleHandles;
        let start = Instant::now();
        for scan in self.pending.into_iter().chain(self.retired) {
            let remaining = Duration::from_secs(3).saturating_sub(start.elapsed());
            let handle = HANDLE(scan.task.as_raw_handle());
            unsafe { CoWaitForMultipleHandles(0, remaining.as_millis() as u32, &[handle]) }
                .map_err(|_| "目录读取线程未及时退出")?;
            let _ = scan.task.join().map_err(|_| "目录读取线程异常")?;
        }
        Ok(())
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

    pub(super) fn rescan(&self, force: bool) -> AppResult<()> {
        if force {
            self.state.borrow_mut().refresh_requested = true;
        }
        self.rescan_after(force, None)
    }

    pub(super) fn rescan_after(
        &self,
        force: bool,
        outcome: Option<&crate::operations::Outcome>,
    ) -> AppResult<()> {
        if self.closed.get() {
            return Ok(());
        }
        let mut s = self.state.borrow_mut();
        if s.press.is_some() || self.controller.active() {
            s.schedule();
            return Ok(());
        }
        let refresh = std::mem::take(&mut s.refresh_requested);
        let force = force || refresh;
        let healthy = self.healthy(&s.source);
        let timed = s.layered && !s.source.layer;
        if force {
            if let Some(old) = s.refresh.pending.take() {
                s.refresh.retired.push(old);
            }
        } else if !s.rescan_due(healthy) {
            return Ok(());
        }
        s.refresh.reap(timed);
        if !force {
            if let Some(scan) = s.refresh.pending.take() {
                // A new notification queues the next batch; it does not
                // invalidate this one. Otherwise a busy file starves all rows.
                let stale = s.revision != scan.revision || s.generation != scan.generation;
                let sweep = (!scan.recent_hint).then_some(scan.started);
                let read = scan.join(timed)?;
                if stale || !healthy {
                    s.schedule();
                    return Ok(());
                }
                if let Some(read) = read {
                    drop(s);
                    return self.install_read(read, false, false, None);
                }
                if let Some(started) = sweep {
                    s.last_scan = started;
                }
                let baseline = s.refresh.baseline.clone().unwrap();
                drop(s);
                self.files.observe_history(&baseline);
                self.state.borrow_mut().images.rescan_bin(false);
                return Ok(());
            }
            if healthy {
                return s.begin_read();
            }
        }
        // F5, settings changes and post-command checks are synchronous.
        // Never join a running Shell STA from a message callback.
        let mut source = s.source.clone();
        let revision = s.revision;
        let scheduled = s.scan_started();
        let started = Instant::now();
        drop(s);
        let rows = source.read();
        if timed {
            crate::check::perf::scanned(scheduled, started.elapsed());
        }
        self.install_read(
            Read {
                source,
                rows,
                revision,
                started,
            },
            force,
            refresh,
            outcome,
        )
    }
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
            app.state.borrow_mut().begin_read()?;
            wait_until_due(&app);
            // A timer first checks Watch::changed, then consumes the read.
            // Make every completion coincide with a distinct later write.
            fs::write(&busy, vec![0u8; len + 1]).unwrap();
            app.state.borrow_mut().schedule();
            app.rescan(false)?;
            let s = app.state.borrow();
            assert!(s.items.iter().any(|item| item.source == added));
            let index = s.items.iter().position(|item| item.source == busy).unwrap();
            assert_eq!(s.stamps[index], Some(version));
            assert!(s.rescan_at.is_some());
        }
        app.state.borrow_mut().begin_read()?;
        wait_until_due(&app);
        app.rescan(false)?;
        let s = app.state.borrow();
        let index = s.items.iter().position(|item| item.source == busy).unwrap();
        assert_eq!(s.stamps[index], snapshot::stamp(busy.as_os_str()));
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
        app.state.borrow_mut().begin_read()?;
        wait_until_due(&app);
        fs::rename(second, &latest).unwrap();
        app.rescan(true)?;
        let generation = app.state.borrow().generation;
        app.rescan(false)?;
        let s = app.state.borrow();
        assert_eq!(s.generation, generation);
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.items[0].source, latest.as_os_str());
        assert!(s.refresh.pending.is_none());
        assert!(s.refresh.retired.is_empty());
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
            state.borrow_mut().begin_read()?;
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
        state.borrow_mut().rescan_at = Some(Instant::now());
        assert!(state.borrow().rescan_due(true));
        app.rescan(false)?;
        wait_until_due(&app);
        app.rescan(false)?;
        assert_eq!(state.borrow().stamps[0], snapshot::stamp(file.as_os_str()));

        // A second stuck call cannot create an unbounded chain of readers.
        let second = stall()?;
        app.rescan(true)?;
        fs::write(&file, b"latest").unwrap();
        state.borrow_mut().rescan_at = Some(Instant::now());
        assert!(!state.borrow().rescan_due(true));
        first.send(()).unwrap();
        wait_until_due(&app);
        app.rescan(false)?;
        wait_until_due(&app);
        app.rescan(false)?;
        assert_eq!(state.borrow().stamps[0], snapshot::stamp(file.as_os_str()));
        state.borrow_mut().begin_read()?;
        second.send(()).unwrap();
        drop(app);
        let s = state.borrow();
        assert!(s.refresh.pending.is_none() && s.refresh.retired.is_empty());
        Ok(())
    })
}
