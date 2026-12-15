//! Pressure protocol v1. This parent prepares two fresh directories before
//! each process starts. The child owns a transparent HWND, not a live session.
//! Deliberately keep failed trials and the exact samples used by each.
#[cfg(test)]
mod containers;
mod measure;
#[cfg(test)]
pub(crate) mod motion;
mod workload;

use super::{Probe, menus::process};
use crate::{AppResult, fixture, snapshot::Bound};
pub(crate) use measure::{scanned, submitted};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
enum Limit<T> {
    AtMost(T),
    Below(T),
    AtLeast(T),
}

impl<T: Copy + PartialOrd + std::fmt::Display> Limit<T> {
    fn threshold(self) -> T {
        match self {
            Self::AtMost(n) | Self::Below(n) | Self::AtLeast(n) => n,
        }
    }

    fn op(self) -> &'static str {
        match self {
            Self::AtMost(_) => "<=",
            Self::Below(_) => "<",
            Self::AtLeast(_) => ">=",
        }
    }

    fn accepts(self, value: T) -> bool {
        match self {
            Self::AtMost(n) => value <= n,
            Self::Below(n) => value < n,
            Self::AtLeast(n) => value >= n,
        }
    }

    fn check(self, metric: &str, observed: T) -> Option<String> {
        (!self.accepts(observed))
            .then(|| format!("{metric} {observed} {} {}", self.op(), self.threshold()))
    }
}

#[derive(Clone, Copy)]
struct Tier {
    idle_cpu: Limit<f64>,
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
    idle_cpu: Limit::AtMost(1.0),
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
    idle_cpu: Limit::AtMost(1.0),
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
    idle_cpu: Limit::Below(1.5),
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

// The worker keeps exit 1 for all failed checks. Only a complete failed
// trial may publish a receipt, in its own locked directory after measurement.
// Never infer a budget failure from an exit code or parse the stdout stream.
const RECEIPT: &str = "perf-failure.txt";

#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    Launch,
    Timeout,
    Internal,
    Invariant,
    Budget(Vec<String>),
}

impl Failure {
    fn reason(&self) -> &'static str {
        match self {
            Self::Launch => "launch_failed",
            Self::Timeout => "timeout",
            Self::Internal => "internal_error",
            Self::Invariant => "invariant_failed",
            Self::Budget(_) => "budget_exceeded",
        }
    }

    pub(crate) fn from_report(root: &Path) -> Self {
        let Ok(file) = fixture::fixed::read_lease(&root.join(RECEIPT)) else {
            return Self::Internal;
        };
        let mut text = String::new();
        if file.take(4097).read_to_string(&mut text).is_err() || text.len() > 4096 {
            return Self::Internal;
        }
        Self::parse(&text).unwrap_or(Self::Internal)
    }

    fn parse(text: &str) -> Option<Self> {
        if text == "invariant\n" {
            return Some(Self::Invariant);
        }
        let mut violations = Vec::new();
        for line in text.strip_suffix('\n')?.split('\n') {
            let [scenario, metric, observed, op, threshold]: [&str; 5] =
                line.split(' ').collect::<Vec<_>>().try_into().ok()?;
            let observed = observed.parse::<f64>().ok()?;
            let threshold = threshold.parse::<f64>().ok()?;
            let limit = match op {
                "<=" => Limit::AtMost(threshold),
                "<" => Limit::Below(threshold),
                ">=" => Limit::AtLeast(threshold),
                _ => return None,
            };
            if !REQUIRED.contains(&scenario)
                || metric.is_empty()
                || !metric
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                || !observed.is_finite()
                || !threshold.is_finite()
                || limit.accepts(observed)
            {
                return None;
            }
            violations.push(format!(
                r#"{{"scenario":"{scenario}","metric":"{metric}","observed":{observed},"op":"{op}","threshold":{threshold}}}"#
            ));
        }
        Some(Self::Budget(violations))
    }
}

fn summary(tier: &str, round: u32, failure: Option<&Failure>) -> String {
    let (status, reason) = match failure {
        Some(error) => ("fail", error.reason()),
        None => ("pass", ""),
    };
    let metrics = match failure {
        Some(Failure::Budget(violations)) => violations.join(","),
        _ => String::new(),
    };
    format!(
        r#"{{"scenario":"round","tier":"{tier}","round":{round},"expected":"all scenarios and clean exit","actual":"{status}","status":"{status}","reason":"{reason}","evidence":"stdout","violations":[{metrics}]}}"#
    )
}

pub(crate) fn run(selected: Option<&Job>) -> AppResult<()> {
    if cfg!(debug_assertions) {
        println!(
            r#"{{"scenario":"profile","expected":"release","actual":"debug","status":"blocked","reason":"release_required","evidence":"stdout"}}"#
        );
        return Err("压力检查必须使用 release".into());
    }
    let mut failures = 0;
    let jobs = selected.map_or(JOBS.as_slice(), std::slice::from_ref);
    for job in jobs.iter().filter(|j| selected.is_some() || !j.long) {
        let rounds = if job.long { 1 } else { 3 };
        for round in 1..=rounds {
            let tier = job.tier.name;
            println!(
                r#"{{"protocol":"perf-v1","tier":"{tier}","round":{round},"rounds":{rounds},"items":{},"idle_s":{},"profile":"release","cache":"new_process_system_cache_retained","input":"owned_postmessage_to_update_layered_window","desktop":"non_input","explorer":false}}"#,
                job.tier.count,
                job.idle_secs()
            );
            let error = process::run_perf(job).err();
            failures += u32::from(error.is_some());
            println!("{}", summary(tier, round, error.as_ref()));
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
    invariant_failed: bool,
    violations: String,
}

impl Report<'_> {
    fn record(&mut self, scenario: &str, expected: String, actual: String, passed: bool) {
        self.record_metrics(scenario, expected, actual, passed, &[]);
    }

    fn record_metrics(
        &mut self,
        scenario: &str,
        expected: String,
        actual: String,
        invariant: bool,
        limits: &[Option<String>],
    ) {
        let Some(index) = self.missing.iter().position(|&s| s == scenario) else {
            self.invariant_failed = true;
            return;
        };
        self.missing.remove(index);
        let before = self.violations.len();
        for exceeded in limits.iter().flatten() {
            self.violations
                .push_str(&format!("{scenario} {exceeded}\n"));
        }
        let (status, reason) = if self.violations.len() != before {
            ("fail", "budget_exceeded")
        } else if !invariant {
            ("fail", "invariant_failed")
        } else {
            ("pass", "")
        };
        self.invariant_failed |= !invariant;
        println!(
            r#"{{"scenario":"{scenario}","tier":"{}","expected":{expected},"actual":{actual},"status":"{status}","reason":"{reason}","evidence":"{}"}}"#,
            self.job.tier.name, self.path
        );
    }

    fn finish(&self, root: &Path) -> AppResult<()> {
        if !self.missing.is_empty() {
            return Err("压力检查场景不完整".into());
        }
        let receipt = if !self.violations.is_empty() {
            &self.violations
        } else if self.invariant_failed {
            "invariant\n"
        } else {
            return Ok(());
        };
        File::create_new(root.join(RECEIPT))
            .and_then(|mut f| f.write_all(receipt.as_bytes()))
            .map_err(|_| "无法写入压力检查失败记录")?;
        Err("压力检查未达到预算或场景不完整".into())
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
        invariant_failed: false,
        violations: String::new(),
    };
    let result = workload::exercise(&mut report, root);
    for scenario in &report.missing {
        println!(
            r#"{{"scenario":"{scenario}","tier":"{}","expected":"perf-v1","actual":null,"status":"missing","reason":"incomplete_trial","evidence":"{}"}}"#,
            job.tier.name, report.path
        );
    }
    result?;
    report.finish(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_cpu_is_strict_only_for_overflow() {
        for job in &JOBS {
            let cpu = job.tier.idle_cpu;
            if job.tier.count == 2048 {
                assert_eq!((cpu.op(), cpu.threshold()), ("<", 1.5));
                assert!(cpu.accepts(1.499));
                assert!(!cpu.accepts(1.5));
            } else {
                assert_eq!((cpu.op(), cpu.threshold()), ("<=", 1.0));
                assert!(cpu.accepts(1.0));
                assert!(!cpu.accepts(1.001));
            }
        }
    }

    #[test]
    fn round_reports_the_metrics_that_exceeded_their_limits() -> AppResult<()> {
        let root = fixture::fresh_dir("perf-receipt")?;
        let _pin = Bound::directory(&root)?.lock_directory()?;
        let mut report = Report {
            job: &JOBS[2],
            path: "target/isolated".into(),
            missing: vec!["idle", "drag"],
            invariant_failed: false,
            violations: String::new(),
        };
        report.record_metrics(
            "idle",
            "{}".into(),
            "{}".into(),
            true,
            &[
                OVERFLOW.idle_cpu.check("one_core_pct", 1.5),
                Limit::AtMost(3).check("gdi_growth", 3),
            ],
        );
        assert!(report.finish(&root).is_err());
        assert_eq!(Failure::from_report(&root), Failure::Internal);
        report.record_metrics(
            "drag",
            "{}".into(),
            "{}".into(),
            true,
            &[
                Limit::AtMost(16700).check("p50_us", 16800),
                Limit::AtMost(33400).check("p95_us", 34100),
            ],
        );
        assert!(report.finish(&root).is_err());
        let failed = Failure::from_report(&root);
        let json = summary("overflow", 3, Some(&failed));
        assert!(json.contains(r#""round":3"#));
        assert!(json.contains(r#""reason":"budget_exceeded""#));
        assert!(json.contains(
            r#"{"scenario":"idle","metric":"one_core_pct","observed":1.5,"op":"<","threshold":1.5}"#
        ));
        assert!(json.contains(
            r#"{"scenario":"drag","metric":"p50_us","observed":16800,"op":"<=","threshold":16700}"#
        ));
        assert!(json.contains(r#""metric":"p95_us""#));
        assert!(!json.contains("gdi_growth"));
        Ok(())
    }

    #[test]
    fn non_budget_outcomes_are_distinct_and_malformed_receipts_are_rejected() {
        assert!(summary("daily", 1, None).contains(r#""status":"pass","reason":"""#));
        for (error, reason) in [
            (Failure::Launch, "launch_failed"),
            (Failure::Timeout, "timeout"),
            (Failure::Internal, "internal_error"),
            (Failure::parse("invariant\n").unwrap(), "invariant_failed"),
        ] {
            let json = summary("daily", 1, Some(&error));
            assert!(json.contains(&format!(r#""status":"fail","reason":"{reason}""#)));
            assert!(json.contains(r#""violations":[]"#));
        }
        for invalid in [
            "",
            "idle cpu NaN <= 1\n",
            "idle cpu 1 <= 1\n",
            "idle cpu 2 <= 1",
            "idle bad\"id 2 <= 1\n",
        ] {
            assert!(Failure::parse(invalid).is_none());
        }
    }
}
