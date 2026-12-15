use super::{AppResult, Limit, Probe, Report};
use crate::{check::INPUT, shell::error};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::{GetCurrentObject, HDC, OBJ_BITMAP},
    System::{ProcessStatus::*, SystemInformation::GetSystemTimePreciseAsFileTime, Threading::*},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub id: u64,
    pub bitmap: usize,
    pub generation: u64,
    pub draw: Instant,
    pub submit: Instant,
    pub at: Instant,
}

thread_local! {
    static LAST: Cell<Option<Frame>> = const { Cell::new(None) };
    static SCANS: Cell<[u64; 3]> = const { Cell::new([0; 3]) };
}

pub(crate) fn scanned(event: bool, elapsed: Duration) {
    let mut totals = SCANS.get();
    totals[usize::from(event)] += 1;
    totals[2] += us(elapsed);
    SCANS.set(totals);
}

// Only a successful UpdateLayeredWindow on the isolated pressure HWND
// reports a frame. Neither WM_PRINTCLIENT nor InvalidateRect can signal it.
pub(crate) fn submitted(draw: Instant, submit: Instant, generation: u64, dc: HDC) {
    let at = Instant::now();
    let bitmap = unsafe { GetCurrentObject(dc, OBJ_BITMAP) }.0 as usize;
    let id = LAST.get().map_or(1, |f| f.id + 1);
    LAST.set(Some(Frame {
        id,
        bitmap,
        generation,
        draw,
        submit,
        at,
    }));
}

pub(super) fn frame() -> AppResult<Frame> {
    LAST.get().ok_or_else(|| "图层尚未提交".into())
}

pub(super) fn us(d: Duration) -> u64 {
    d.as_nanos().div_ceil(1000) as u64
}

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

fn times() -> AppResult<(u64, u64)> {
    let mut created = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut FILETIME::default(),
            &mut kernel,
            &mut user,
        )
        .map_err(error)?;
    }
    Ok((ticks(created), ticks(kernel) + ticks(user)))
}

// Translate the process creation FILETIME to one monotonic origin once.
// Includes loader, COM, initial scan and window setup, not sample generation.
pub(super) fn birth() -> AppResult<Instant> {
    let (created, _) = times()?;
    let wall = ticks(unsafe { GetSystemTimePreciseAsFileTime() });
    let now = Instant::now();
    let age = wall
        .checked_sub(created)
        .filter(|&d| d < 600_000_000)
        .ok_or("进程时间无效")?;
    now.checked_sub(Duration::from_nanos(age * 100))
        .ok_or_else(|| "进程时间无效".into())
}

#[derive(Clone, Copy, Default)]
struct Usage {
    bytes: usize,
    gdi: u32,
    user: u32,
    cpu: u64,
}

#[derive(Default)]
pub(super) struct Trend {
    peak: Usage,
    samples: usize,
}

impl Trend {
    fn sample(&mut self) -> AppResult<Usage> {
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let bytes = size_of_val(&memory) as u32;
        memory.cb = bytes;
        let current = unsafe {
            let process = GetCurrentProcess();
            GetProcessMemoryInfo(process, (&raw mut memory).cast(), bytes).map_err(error)?;
            let gdi = GetGuiResources(process, GR_GDIOBJECTS);
            let user = GetGuiResources(process, GR_USEROBJECTS);
            verify!(memory.PrivateUsage > 0 && gdi > 0 && user > 0);
            self.peak.gdi = self
                .peak
                .gdi
                .max(GetGuiResources(process, GR_GDIOBJECTS_PEAK))
                .max(gdi);
            self.peak.user = self
                .peak
                .user
                .max(GetGuiResources(process, GR_USEROBJECTS_PEAK))
                .max(user);
            self.peak.bytes = self.peak.bytes.max(memory.PrivateUsage);
            Usage {
                bytes: memory.PrivateUsage,
                gdi,
                user,
                cpu: times()?.1,
            }
        };
        self.samples += 1;
        Ok(current)
    }

    pub(super) fn checkpoint(&mut self, point: &str) -> AppResult<()> {
        let s = self.sample()?;
        println!(
            r#"{{"point":"{point}","frame":{},"private_bytes":{},"gdi":{},"user":{},"cpu_100ns":{}}}"#,
            frame()?.id,
            s.bytes,
            s.gdi,
            s.user,
            s.cpu
        );
        Ok(())
    }

    pub(super) fn idle(&mut self, p: &Probe, report: &mut Report) -> AppResult<()> {
        let seconds = report.job.idle_secs();
        let step = if report.job.long { 60 } else { 2 };
        let initial = self.sample()?;
        let initial_frame = frame()?.id;
        SCANS.set([0; 3]);
        let start = Instant::now();
        let mut end = initial;
        let mut elapsed = Duration::ZERO;
        for offset in (0..=seconds).step_by(step) {
            let due = start + Duration::from_secs(offset.into());
            while Instant::now() < due {
                pump(p, due, |_| false)?;
            }
            end = self.sample()?;
            elapsed = start.elapsed();
            println!(
                r#"{{"point":"idle","elapsed_us":{},"frame":{},"private_bytes":{},"gdi":{},"user":{},"cpu_100ns":{}}}"#,
                us(elapsed),
                frame()?.id,
                end.bytes,
                end.gdi,
                end.user,
                end.cpu
            );
        }
        let cpu = (end.cpu - initial.cpu) as f64 / (elapsed.as_secs_f64() * 100_000.);
        let bytes = end.bytes as i64 - initial.bytes as i64;
        let gdi = i64::from(end.gdi) - i64::from(initial.gdi);
        let user = i64::from(end.user) - i64::from(initial.user);
        let frames = frame()?.id - initial_frame;
        let [periodic, events, read_us] = SCANS.get();
        println!(
            r#"{{"point":"idle_scans","periodic":{periodic},"scheduled":{events},"read_wall_us":{read_us}}}"#
        );
        let idle_cpu = report.job.tier.idle_cpu;
        report.record_metrics("idle",
            format!(r#"{{"min_s":{seconds},"one_core_pct_max":{},"one_core_pct_op":"{}","private_growth_max":16777216,"gdi_growth_max":3,"user_growth_max":3}}"#, idle_cpu.threshold(), idle_cpu.op()),
            format!(r#"{{"elapsed_us":{},"one_core_pct":{cpu},"private_growth":{bytes},"gdi_growth":{gdi},"user_growth":{user},"frames":{frames}}}"#, us(elapsed)),
            true,
            &[
                Limit::AtLeast(u64::from(seconds)).check("elapsed_s", elapsed.as_secs()),
                idle_cpu.check("one_core_pct", cpu),
                Limit::AtMost(16 << 20).check("private_growth", bytes),
                Limit::AtMost(3).check("gdi_growth", gdi),
                Limit::AtMost(3).check("user_growth", user),
            ]);
        let limit = report.job.tier.memory_mib << 20;
        report.record_metrics(
            "resources",
            format!(r#"{{"sampled_private_max":{limit},"gdi_max":200,"user_max":200}}"#),
            format!(
                r#"{{"samples":{},"sampled_private_peak":{},"gdi_peak":{},"user_peak":{}}}"#,
                self.samples, self.peak.bytes, self.peak.gdi, self.peak.user
            ),
            true,
            &[
                Limit::AtMost(limit).check("sampled_private_peak", self.peak.bytes),
                Limit::AtMost(200).check("gdi_peak", self.peak.gdi),
                Limit::AtMost(200).check("user_peak", self.peak.user),
            ],
        );
        Ok(())
    }
}

pub(super) fn pump(
    p: &Probe,
    deadline: Instant,
    mut permit: impl FnMut(&MSG) -> bool,
) -> AppResult<()> {
    unsafe {
        let mut m = MSG::default();
        if PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            verify!(m.message != WM_QUIT);
            if permit(&m) {
                INPUT.set(Some((m.hwnd, m.message, m.wParam, m.lParam)));
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
            INPUT.set(None);
            p.window.check_error()?;
            verify!(p.window.last_error.borrow().is_none());
        } else {
            let ms = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            verify!(
                MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
                    != WAIT_FAILED
            );
        }
    }
    Ok(())
}

/// Observe both real wake paths without synthesizing a tick or forcing a paint.
#[cfg(test)]
pub(super) fn pump_timer(p: &Probe, deadline: Instant) -> AppResult<Option<(usize, u32, Instant)>> {
    let mut timer = None;
    pump(p, deadline, |m| {
        if m.hwnd == p.window.hwnd && matches!(m.message, WM_TIMER | crate::window::SHELF_WAKE) {
            timer = Some((m.wParam.0, m.message, Instant::now()));
        }
        false
    })?;
    Ok(timer)
}

pub(super) fn wait(
    p: &Probe,
    seconds: u64,
    mut ready: impl FnMut(Frame) -> bool,
) -> AppResult<Frame> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let f = frame()?;
        if ready(f) {
            return Ok(f);
        }
        verify!(Instant::now() < deadline);
        pump(p, deadline, |_| false)?;
    }
}

pub(super) struct Event {
    pub frame: Frame,
    // End-to-end, queue, dispatch-to-draw, raster, ULW (all in µs).
    pub us: [u64; 5],
}

// One outstanding owned input at a time. Do not force WM_PAINT or call
// draw here: queue delay, timer work and actual paint scheduling all count.
pub(super) fn event(p: &Probe, msg: u32, w: usize, l: isize) -> AppResult<Event> {
    let hwnd = p.window.hwnd;
    let begin = Instant::now();
    unsafe { PostMessageW(Some(hwnd), msg, WPARAM(w), LPARAM(l)) }.map_err(error)?;
    let deadline = begin + Duration::from_secs(10);
    let mut dispatched = None;
    loop {
        verify!(Instant::now() < deadline);
        pump(p, deadline, |m| {
            if dispatched.is_none()
                && m.hwnd == hwnd
                && m.message == msg
                && m.wParam.0 == w
                && m.lParam.0 == l
            {
                dispatched = Some(Instant::now());
                true
            } else {
                false
            }
        })?;
        let f = frame()?;
        if let Some(dispatch) = dispatched
            && f.draw >= dispatch
        {
            return Ok(Event {
                frame: f,
                us: [
                    us(f.at - begin),
                    us(dispatch - begin),
                    us(f.draw - dispatch),
                    us(f.submit - f.draw),
                    us(f.at - f.submit),
                ],
            });
        }
    }
}

fn percentile(rows: &[[u64; 5]], column: usize, q: usize) -> u64 {
    let mut values: Vec<_> = rows.iter().map(|r| r[column]).collect();
    values.sort_unstable();
    values[(values.len() * q).div_ceil(100) - 1]
}

#[test]
fn tail_uses_nearest_rank_and_retains_outliers() {
    let data: Vec<_> = (1..=60).rev().map(|i| [i; 5]).collect();
    assert_eq!(percentile(&data, 0, 50), 30);
    assert_eq!(percentile(&data, 0, 95), 57);
    assert_eq!(percentile(&data[..24], 3, 95), 59);
}

impl Trend {
    pub(super) fn series(
        &mut self,
        report: &mut Report,
        name: &str,
        count: usize,
        mut send: impl FnMut(usize) -> AppResult<Event>,
    ) -> AppResult<()> {
        let mut rows = Vec::with_capacity(count);
        for i in 0..count {
            rows.push(send(i)?.us);
            self.sample()?;
        }
        let p50 = percentile(&rows, 0, 50);
        let p95 = percentile(&rows, 0, 95);
        let zoom = name == "zoom";
        let limit = if zoom {
            report.job.tier.zoom_ms * 1000
        } else {
            33400
        };
        println!(
            r#"{{"series":"{name}","columns_us":["post_to_ulw","queue","dispatch_to_draw","draw","ulw"],"rows":{rows:?}}}"#
        );
        let median = if zoom { "null" } else { "16700" };
        report.record_metrics(name,
            format!(r#"{{"frames":{count},"p50_us_max":{median},"p95_us_max":{limit}}}"#),
            format!(r#"{{"frames":{},"p50_us":{p50},"p95_us":{p95},"peak_us":{},"dispatch_to_draw_p50_us":{},"draw_p50_us":{},"ulw_p50_us":{}}}"#,rows.len(),percentile(&rows,0,100),percentile(&rows,2,50),percentile(&rows,3,50),percentile(&rows,4,50)),
            rows.len() == count,
            &[
                if zoom { None } else { Limit::AtMost(16700).check("p50_us", p50) },
                Limit::AtMost(limit).check("p95_us", p95),
            ]);
        self.checkpoint(name)
    }
}
