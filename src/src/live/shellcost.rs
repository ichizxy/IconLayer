//! Diagnostic only: run each ignored test in its own release process.
//! Compare the local branch of desktop_items on two generated IShellFolders
//! against the same dual-root scan used by the P8 window fixture. Round 0
//! does full opens; subsequent rounds include the cost of building the
//! automatic reader's short-lived index in shell_us.
use super::*;
use crate::{check, fixture, shell, snapshot::Source};
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant, UNIX_EPOCH},
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn cpu_us() -> AppResult<u64> {
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut kernel,
            &mut user,
        )
        .map_err(error)?;
    }
    Ok((ticks(kernel) + ticks(user)) / 10)
}

fn name(item: &IShellItem, kind: SIGDN) -> AppResult<OsString> {
    unsafe {
        let text = item.GetDisplayName(kind).map_err(error)?;
        let value = OsString::from_wide(text.as_wide());
        CoTaskMemFree(Some(text.0.cast()));
        Ok(value)
    }
}

// Restrict this comparison to visible local files. Never substitute the
// desktop namespace for a failed binding, or stamp a path outside its root.
fn enumerate(
    base: &Path,
    folder: &IShellFolder,
    rows: &mut Vec<Entry>,
    stamps: &mut Duration,
    recheck: &impl Fn(&std::ffi::OsStr) -> Option<snapshot::Stamp>,
    reused: &mut usize,
) -> AppResult<()> {
    unsafe {
        let mut list = None;
        let flags = (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32;
        folder
            .EnumObjects(HWND::default(), flags, &mut list)
            .ok()
            .map_err(error)?;
        let list = list.ok_or("missing fixture enumerator")?;
        loop {
            let mut pidl = [std::ptr::null_mut()];
            let result = list.Next(&mut pidl, None);
            if result == S_FALSE {
                return Ok(());
            }
            result.ok().map_err(error)?;
            let item = SHCreateItemWithParent(None, folder, pidl[0]);
            CoTaskMemFree(Some(pidl[0].cast()));
            let item: IShellItem = item.map_err(error)?;
            let flags = item
                .GetAttributes(SFGAO_HIDDEN | SFGAO_SYSTEM | SFGAO_FILESYSTEM)
                .map_err(error)?;
            assert!(flags.contains(SFGAO_FILESYSTEM) && !flags.contains(SFGAO_HIDDEN));
            let source = name(&item, SIGDN_FILESYSPATH)?;
            assert!(Path::new(&source).parent() == Some(base));
            let start = Instant::now();
            let known = recheck(&source);
            *reused += usize::from(known.is_some());
            let version = known
                .or_else(|| snapshot::stamp(&source))
                .filter(|v| v.local() && !v.is_directory());
            *stamps += start.elapsed();
            assert!(version.is_some());
            let parsing = name(&item, SIGDN_DESKTOPABSOLUTEPARSING)?;
            let name = name(&item, SIGDN_NORMALDISPLAY)?
                .to_string_lossy()
                .into_owned();
            rows.push(Entry {
                item: Item { name, source },
                parsing,
                version,
            });
        }
    }
}

fn measure(index: usize, count: usize) -> AppResult<()> {
    if cfg!(debug_assertions) {
        return Err("release required".into());
    }
    crate::session::isolate();
    let name = format!(
        "sync-shellcost-{}-{}",
        id(),
        UNIX_EPOCH.elapsed().unwrap().as_nanos()
    );
    let root = fixture::target()?.join(name);
    let evidence = fixture::evidence(&root);
    let _locks = check::perf::prepare(&check::perf::JOBS[index], &root)?;
    let a = root.join("primary");
    let b = root.join("public");
    let mut source = Source::isolated(&a, &b, Vec::new())?;
    let _sta = shell::Apartment::enter()?;
    let mut previous = HashMap::new();
    for round in 0..=3 {
        let start = Instant::now();
        let first = shell::folder(a.as_os_str())?;
        let second = shell::folder(b.as_os_str())?;
        let bind = start.elapsed();
        let cpu = cpu_us()?;
        let start = Instant::now();
        let mut rows = Vec::new();
        let mut stamps = Duration::ZERO;
        let mut reused = 0;
        {
            let check = source.shell_recheck((round != 0).then_some(&previous));
            enumerate(&a, &first, &mut rows, &mut stamps, &check, &mut reused)?;
            enumerate(&b, &second, &mut rows, &mut stamps, &check, &mut reused)?;
        }
        let mut hints = HashMap::new();
        for row in rows {
            assert!(hints.insert(row.item.source.clone(), row).is_none());
        }
        let extra = start.elapsed();
        let mid = cpu_us()?;
        let start = Instant::now();
        let local = if round == 0 {
            source.read()
        } else {
            source.reconcile(&previous)
        };
        let roots = start.elapsed();
        let end = cpu_us()?;

        assert!(!source.incomplete() && hints.len() == count && local.len() == count);
        for row in local {
            let key = row.item.source;
            let hint = hints.remove(&key).ok_or("missing Shell child")?;
            assert!(
                !hint.item.name.is_empty() && hint.parsing == key && hint.version == row.version
            );
            let old = previous.insert(key, row.version.ok_or("missing version")?);
            assert!(round == 0 || old == row.version);
        }
        assert!(hints.is_empty() && previous.len() == count);
        println!(
            r#"{{"scenario":"N8-v1","pid":{},"round":{round},"expected":{count},"actual":{},"rechecked":{reused},"bind_us":{},"shell_us":{},"stamp_us":{},"roots_us":{},"shell_cpu_us":{},"roots_cpu_us":{},"status":"pass","evidence":"{evidence}"}}"#,
            id(),
            previous.len(),
            bind.as_micros(),
            extra.as_micros(),
            stamps.as_micros(),
            roots.as_micros(),
            mid - cpu,
            end - mid
        );
    }
    Ok(())
}

#[test]
#[ignore = "isolated release timing; run separately with --exact"]
fn daily() -> AppResult<()> {
    measure(0, 96)
}

#[test]
#[ignore = "isolated release timing; run separately with --exact"]
fn thousand() -> AppResult<()> {
    measure(1, 1000)
}
