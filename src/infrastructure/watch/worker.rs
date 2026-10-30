use super::{CatalogUpdate, State, dependencies};
use crate::application::ports::FileCatalog;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, SyncSender},
    },
    time::{Duration, Instant},
};

pub(super) fn run(
    state: Arc<Mutex<State>>,
    events: SyncSender<()>,
    receive: Receiver<()>,
    catalog: impl FileCatalog,
    notify_ui: impl Fn(),
) {
    let rescan = events.clone();
    let errors = Arc::new(Mutex::new(Vec::new()));
    let callback_errors = errors.clone();
    let invalidated = Arc::new(Mutex::new(BTreeSet::new()));
    let callback_invalidated = invalidated.clone();
    let callback_state = state.clone();
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<notify::Event>| {
            let Ok(state) = callback_state.lock() else {
                return;
            };
            if state.stopped {
                return;
            }
            if let Ok(event) = &event {
                if !event.paths.is_empty()
                    && !event.paths.iter().any(|path| {
                        state.roots.iter().any(|root| path.starts_with(root))
                            || state
                                .dependencies
                                .iter()
                                .any(|target| dependencies::affected(target, path))
                    })
                {
                    return;
                }
                if matches!(
                    event.kind,
                    notify::EventKind::Create(_)
                        | notify::EventKind::Remove(_)
                        | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
                ) {
                    if let Ok(mut invalidated) = callback_invalidated.lock() {
                        for path in &event.paths {
                            if state.roots.contains(path)
                                || state
                                    .dependencies
                                    .iter()
                                    .any(|target| dependencies::affected(target, path))
                            {
                                invalidated.insert(path.clone());
                            }
                        }
                    }
                }
            }
            if let Err(error) = event {
                if let Ok(mut errors) = callback_errors.lock() {
                    errors.truncate(15);
                    errors.push(error.to_string());
                }
            }
            let _ = events.try_send(());
        },
        notify::Config::default(),
    )
    .map_err(|error| error.to_string());
    // notify 8.2's Windows backend leaks overwritten duplicate registrations.
    // Explicitly unwatch before reattaching a deleted/recreated directory.
    let mut watched = BTreeSet::new();
    let mut watched_revision = None;
    'scan: while let Some((roots, revision, dependency_targets)) =
        state.lock().ok().and_then(|state| {
            (!state.stopped).then(|| {
                (
                    state.roots.clone(),
                    state.revision,
                    state.dependencies.clone(),
                )
            })
        })
    {
        let cancelled = || {
            state
                .lock()
                .map(|state| state.stopped || state.revision != revision)
                .unwrap_or(true)
        };
        let targets: BTreeSet<_> = roots
            .iter()
            .cloned()
            .chain(roots.iter().filter_map(|r| r.parent().map(PathBuf::from)))
            .chain(dependencies::directories(&dependency_targets))
            .collect();
        let mut watch_errors = errors
            .lock()
            .map(|mut value| std::mem::take(&mut *value))
            .unwrap_or_default();
        if let Ok(watcher) = &mut watcher {
            for obsolete in watched.difference(&targets).cloned().collect::<Vec<_>>() {
                if cancelled() {
                    continue 'scan;
                }
                let _ = watcher.unwatch(&obsolete);
                watched.remove(&obsolete);
            }
            let mut invalid = invalidated
                .lock()
                .map(|mut paths| std::mem::take(&mut *paths))
                .unwrap_or_default();
            if watched_revision != Some(revision) {
                // A superseded pass may have consumed an invalidation before
                // reattaching that path. Revalidate retained watches on root edits.
                invalid.extend(watched.iter().cloned());
                watched_revision = Some(revision);
            }
            for path in &targets {
                if cancelled() {
                    continue 'scan;
                }
                if watched.contains(path) && (invalid.contains(path) || !path.is_dir()) {
                    let _ = watcher.unwatch(path);
                    watched.remove(path);
                }
                if !watched.contains(path) {
                    if cancelled() {
                        continue 'scan;
                    }
                    match watcher.watch(path, RecursiveMode::NonRecursive) {
                        Ok(()) => {
                            watched.insert(path.clone());
                        }
                        Err(error) => watch_errors.push(format!("{}: {error}", path.display())),
                    }
                }
            }
        } else if let Err(error) = &watcher {
            watch_errors.push(error.clone());
        }
        let mut snapshots = Vec::with_capacity(roots.len());
        for root in &roots {
            let Some(snapshot) = catalog.scan_cancellable(root, &cancelled) else {
                continue 'scan;
            };
            snapshots.push(snapshot);
        }
        let (next_dependencies, limited) = dependencies::collect(&snapshots);
        if limited {
            watch_errors.push(format!(
                "快捷方式目标监听超过 {} 项；其余目标在启动或手动刷新时校验",
                dependencies::LIMIT
            ));
        }
        if let Ok(mut state) = state.lock() {
            if state.stopped {
                break;
            }
            if state.revision != revision {
                continue;
            }
            if state.dependencies != next_dependencies {
                state.dependencies = next_dependencies;
                // Re-enter once to attach new watches before rescanning. This
                // closes the first scan -> watch registration observation gap.
                let _ = rescan.try_send(());
            }
            state.latest = Some(CatalogUpdate {
                revision,
                snapshots,
                watch_errors,
            });
            // No filesystem work under this lock. Shutdown/root changes serialize
            // with this short notification, including the last callback in flight.
            notify_ui();
        }
        if receive.recv().is_err() {
            break;
        }
        // Bound debounce even under continuous traffic, without idle polling.
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(400) && !cancelled() {
            if receive.recv_timeout(Duration::from_millis(120)).is_err() {
                break;
            }
        }
    }
    // Drop the watcher here (on its owning worker), then the catalog. Callback
    // storage stays owned by notify until its backend has stopped as well.
}
