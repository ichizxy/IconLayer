//! Pressure protocol v1. This parent prepares two fresh directories before
//! each process starts. The child owns a transparent HWND, not a live session.
//! Deliberately keep failed trials and the exact samples used by each.
#[cfg(test)]
mod containers;
mod measure;
mod workload;

use super::{Probe, menus::process};
use crate::{AppResult, fixture, snapshot::Bound};
pub(crate) use measure::{scanned, submitted};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
struct Tier {
    name: &'static str,
    count: usize,
    frame_ms: u64,
    interactive_ms: u64,
    images_s: u64,
    zoom_ms: u64,
    burst_ms: u64,
    memory_mib: usize,
}

const DAILY: Tier = Tier {
    name: "daily",
    count: 96,
    frame_ms: 500,
    interactive_ms: 650,
    images_s: 15,
    zoom_ms: 80,
    burst_ms: 1000,
    memory_mib: 320,
};
const THOUSAND: Tier = Tier {
    name: "thousand",
    count: 1000,
    frame_ms: 1200,
    interactive_ms: 1500,
    images_s: 45,
    zoom_ms: 140,
    burst_ms: 2000,
    memory_mib: 384,
};
const OVERFLOW: Tier = Tier {
    name: "overflow",
    count: 2048,
    frame_ms: 2000,
    interactive_ms: 2500,
    images_s: 75,
    zoom_ms: 200,
    burst_ms: 3000,
    memory_mib: 512,
};

pub(crate) struct Job {
    pub check: &'static str,
    pub worker: &'static str,
    tier: Tier,
    long: bool,
}

impl Job {
    pub fn idle_secs(&self) -> u32 {
        if self.long { 3600 } else { 12 }
    }
}

macro_rules! job {
    ($tier:ident, $suffix:literal, $long:literal) => {
        Job {
            check: concat!("--check-perf-", $suffix),
            worker: concat!("--check-perf-worker-", $suffix),
            tier: $tier,
            long: $long,
        }
    };
}

pub(crate) static JOBS: [Job; 6] = [
    job!(DAILY, "daily", false),
    job!(THOUSAND, "thousand", false),
    job!(OVERFLOW, "overflow", false),
    job!(DAILY, "idle-daily", true),
    job!(THOUSAND, "idle-thousand", true),
    job!(OVERFLOW, "idle-overflow", true),
];

pub(crate) fn flags() -> impl Iterator<Item = &'static str> {
    JOBS.iter().flat_map(|j| [j.check, j.worker])
}

pub(crate) fn option(arg: &OsStr) -> bool {
    arg == "--check-perf" || JOBS.iter().any(|j| arg == j.check)
}

pub(crate) fn run(arg: &OsStr) -> AppResult<()> {
    if cfg!(debug_assertions) {
        println!(
            r#"{{"scenario":"profile","expected":"release","actual":"debug","status":"blocked","reason":"release_required","evidence":"stdout"}}"#
        );
        return Err("压力检查必须使用 release".into());
    }
    let mut failures = 0;
    for job in JOBS
        .iter()
        .filter(|j| arg == j.check || (arg == "--check-perf" && !j.long))
    {
        let rounds = if job.long { 1 } else { 3 };
        for round in 1..=rounds {
            let tier = job.tier.name;
            println!(
                r#"{{"protocol":"perf-v1","tier":"{tier}","round":{round},"rounds":{rounds},"items":{},"idle_s":{},"profile":"release","cache":"new_process_system_cache_retained","input":"owned_postmessage_to_update_layered_window","desktop":"non_input","explorer":false}}"#,
                job.tier.count,
                job.idle_secs()
            );
            let result = process::run(job.check);
            let (status, reason) = if result.is_ok() {
                ("pass", "")
            } else {
                failures += 1;
                ("fail", "worker_failed_or_missing")
            };
            println!(
                r#"{{"scenario":"round","tier":"{tier}","round":{round},"expected":"all scenarios and clean exit","actual":"{status}","status":"{status}","reason":"{reason}","evidence":"stdout"}}"#
            );
        }
    }
    if failures > 0 {
        Err(format!("压力检查有 {failures} 轮未通过"))
    } else {
        Ok(())
    }
}

const BURST: usize = 32;

fn sample(root: &Path, id: usize) -> PathBuf {
    // Two roots, different names. Alternate PNGs between directories.
    let folder = if (id + id / 16).is_multiple_of(2) {
        "primary"
    } else {
        "public"
    };
    let ext = if id.is_multiple_of(16) { "png" } else { "txt" };
    root.join(folder).join(format!("{id:04}.{ext}"))
}

fn generate(root: &Path, range: std::ops::Range<usize>) -> AppResult<()> {
    for id in range {
        let mut file = File::create_new(sample(root, id)).map_err(|_| "样本分配失败")?;
        if id.is_multiple_of(16) {
            fixture::landscape([2, 6, 8][id / 16 % 3]).write(file)?;
        } else {
            writeln!(file, "perf-v1 {id:04}").map_err(|_| "样本写入失败")?;
        }
    }
    Ok(())
}

pub(crate) fn prepare(job: &Job, root: &Path) -> AppResult<Vec<File>> {
    let mut locks = vec![Bound::directory(&fixture::target()?)?.lock_directory()?];
    for path in [root.to_owned(), root.join("primary"), root.join("public")] {
        fs::create_dir(&path).map_err(|_| "不能独占压力目录")?;
        locks.push(Bound::directory(&path)?.lock_directory()?);
    }
    generate(root, 0..job.tier.count)?;
    Ok(locks)
}

// A scenario missing even because of an earlier failure must not go green.
const REQUIRED: [&str; 12] = [
    "environment",
    "first_frame",
    "interactive",
    "images",
    "initial_layout",
    "marquee",
    "drag",
    "zoom",
    "burst",
    "final_layout",
    "idle",
    "resources",
];

struct Report<'a> {
    job: &'a Job,
    path: String,
    missing: Vec<&'static str>,
    failed: bool,
}

impl Report<'_> {
    fn record(&mut self, scenario: &str, expected: String, actual: String, passed: bool) {
        let Some(index) = self.missing.iter().position(|&s| s == scenario) else {
            self.failed = true;
            return;
        };
        self.missing.remove(index);
        self.failed |= !passed;
        let (status, reason) = if passed {
            ("pass", "")
        } else {
            ("fail", "budget_or_invariant")
        };
        println!(
            r#"{{"scenario":"{scenario}","tier":"{}","expected":{expected},"actual":{actual},"status":"{status}","reason":"{reason}","evidence":"{}"}}"#,
            self.job.tier.name, self.path
        );
    }
}

pub(crate) fn child(job: &Job, root: &Path) -> AppResult<()> {
    let mut report = Report {
        job,
        path: format!(
            "target/{}",
            root.file_name().ok_or("夹具目录名无效")?.to_string_lossy()
        ),
        missing: REQUIRED.to_vec(),
        failed: false,
    };
    let result = workload::exercise(&mut report, root);
    for scenario in &report.missing {
        println!(
            r#"{{"scenario":"{scenario}","tier":"{}","expected":"perf-v1","actual":null,"status":"missing","reason":"incomplete_trial","evidence":"{}"}}"#,
            job.tier.name, report.path
        );
    }
    result?;
    if report.failed || !report.missing.is_empty() {
        Err("压力检查未达到预算或场景不完整".into())
    } else {
        Ok(())
    }
}
