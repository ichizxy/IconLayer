//! Disposable native Shell experiments. Explicit --live-desktop modes position
//! only their newly created shortcuts in Explorer; other modes use owned views.
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod cases;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod suppression;

#[cfg(windows)]
use std::{path::PathBuf, time::SystemTime};
#[cfg(windows)]
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

#[cfg(windows)]
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(windows)]
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("桌面排除实验需要 Windows。");
}

#[cfg(windows)]
fn run() -> Result<()> {
    unsafe { OleInitialize(None)? };
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() }
        }
    }
    let _ole = Ole;
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--desktop-snapshot") {
        println!(
            "{}",
            serde_json::to_string_pretty(&host::desktop_snapshot()?)?
        );
        return Ok(());
    }
    if let Some(index) = args.iter().position(|arg| arg == "--live-cleanup-watch") {
        let journal = args.get(index + 1).ok_or("Missing cleanup journal")?;
        let pid = args
            .get(index + 2)
            .ok_or("Missing controller PID")?
            .parse()?;
        return live::watch(std::path::Path::new(journal), pid);
    }
    if args
        .iter()
        .any(|arg| arg == "--live-desktop" || arg == "--live-desktop-check")
    {
        return live::run(args.iter().any(|arg| arg == "--live-desktop-check"));
    }
    if std::env::args().any(|arg| arg == "--preview" || arg == "--preview-check") {
        return preview::run(std::env::args().any(|arg| arg == "--preview-check"));
    }
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_millis();
    let output = PathBuf::from(env!("DESKTOP_EXPERIMENT_ROOT")).join(format!(
        "test/output/desktop-exclusion-{stamp}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&output)?;
    let fixture = output.join("fixture");
    std::fs::create_dir(&fixture)?;
    for name in ["inside.txt", "outside.txt", "outside-second.txt"] {
        std::fs::write(fixture.join(name), format!("disposable probe: {name}\n"))?;
    }
    let before = host::desktop_snapshot()?;
    let mut reports = Vec::new();
    let mut resources = Vec::new();
    // Each case gets a new view, so a broken removal/position cannot taint the next case.
    for round in 1..=2 {
        let round_output = output.join(format!("round-{round}"));
        std::fs::create_dir(&round_output)?;
        for mode in ["remove", "suppress", "parking", "native_fence"] {
            eprintln!("probe: round {round}, {mode}");
            let result = cases::run(mode, &fixture, &round_output);
            let mut report = match result {
                Ok(report) => report,
                Err(error) => serde_json::json!({"case": mode, "harness_error": error.to_string()}),
            };
            report["round"] = serde_json::json!(round);
            host::pump(100);
            report["resources_after_case"] = serde_json::json!(host::resources());
            report["owned_windows_after_case"] = serde_json::json!(host::owned_windows());
            reports.push(report);
        }
        host::pump(200);
        resources.push(host::resources());
    }
    let after = host::desktop_snapshot()?;
    let files_unchanged = ["inside.txt", "outside.txt", "outside-second.txt"]
        .iter()
        .all(|name| {
            std::fs::read(fixture.join(name)).ok()
                == Some(format!("disposable probe: {name}\n").into_bytes())
        });
    let clean = before == after && files_unchanged;
    let no_errors = reports.iter().all(|r| r.get("harness_error").is_none());
    let report = serde_json::json!({
        "scope": "own-process Shell views over three disposable files; no Explorer injection",
        "real_desktop_unchanged": before == after,
        "fixture_contents_unchanged": files_unchanged,
        "desktop_before": before, "desktop_after": after,
        "cases": reports,
        "gdi_user_after_each_round": resources,
        "resources_stable_between_rounds": resources[0] == resources[1],
        "production_enabled": false,
        "harness_completed": no_errors && clean,
        "note": "Completion does not mean every candidate works. Inspect observations and limitations. WM_PRINT is not a physical desktop or DWM test."
    });
    std::fs::write(
        output.join("result.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{}", output.join("result.json").display());
    if !clean || !no_errors {
        return Err("Probe incomplete or preservation check failed; inspect result.json".into());
    }
    Ok(())
}
