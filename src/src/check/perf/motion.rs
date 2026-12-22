//! Opt-in HWND dispatch observations on a private desktop, not presented FPS.
use crate::{AppResult, settings::theme::Controls, shell::error};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{BOOL, PCWSTR},
};

pub(crate) const STEPS: usize = 12;

pub(crate) struct Output {
    pub work: RECT,
    pub dpi: u32,
    hz: u32,
}

pub(crate) fn fastest() -> AppResult<Output> {
    assert!(crate::session::isolated());
    if !crate::animation::motion_enabled() || crate::render::Contrast::detect().is_some() {
        return Err("无法采样：系统动画不可用或已启用高对比度".into());
    }
    unsafe extern "system" fn visit(h: HMONITOR, _: HDC, _: *mut RECT, param: LPARAM) -> BOOL {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as _;
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as _,
            ..Default::default()
        };
        let (mut dpi, mut y) = (0, 0);
        unsafe {
            let best = &mut *(param.0 as *mut Option<Output>);
            if GetMonitorInfoW(h, &mut info.monitorInfo).as_bool()
                && EnumDisplaySettingsW(
                    PCWSTR(info.szDevice.as_ptr()),
                    ENUM_CURRENT_SETTINGS,
                    &mut mode,
                )
                .as_bool()
                && mode.dmFields.contains(DM_DISPLAYFREQUENCY)
                && mode.dmDisplayFrequency > 1
                && GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dpi, &mut y).is_ok()
                && best.as_ref().is_none_or(|o| mode.dmDisplayFrequency > o.hz)
            {
                *best = Some(Output {
                    work: info.monitorInfo.rcWork,
                    dpi,
                    hz: mode.dmDisplayFrequency,
                });
            }
        }
        true.into()
    }
    let mut best: Option<Output> = None;
    unsafe { EnumDisplayMonitors(None, None, Some(visit), LPARAM((&raw mut best) as _)) }
        .ok()
        .map_err(error)?;
    best.ok_or_else(|| "无法采样：没有可读取刷新率和 DPI 的显示器".into())
}

fn stats(name: &str, mut data: Vec<Duration>) {
    data.sort_unstable();
    let n = data.len();
    let rank = |p: usize| data[(n * p).div_ceil(100) - 1].as_micros();
    println!(
        "{name}: n={n} p50_us={} p95_us={} max_us={}",
        rank(50),
        rank(95),
        rank(100)
    );
}

impl Output {
    pub fn observe(
        &self,
        name: &str,
        hwnd: HWND,
        mut input: impl FnMut(usize),
        marker: impl Fn() -> (bool, f64),
        running: impl Fn() -> bool,
    ) -> AppResult<()> {
        const STEP: usize = 0x7011;
        const IDLE: usize = 0x7012;
        let mut r = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut r) }.map_err(error)?;
        let hz = crate::screens::animation_hz(hwnd);
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let w = self.work;
        if hz != self.hz
            || dpi != self.dpi
            || r.left < w.left
            || r.right > w.right
            || r.top < w.top
            || r.bottom > w.bottom
        {
            return Err(format!(
                "无法采样：窗口 {r:?} {hz}Hz/{dpi}dpi 不匹配最快工作区 {w:?} {}Hz/{}dpi",
                self.hz, self.dpi
            ));
        }
        println!(
            "motion {name}: hz={hz} dpi={dpi} hwnd_px={}x{}",
            r.right - r.left,
            r.bottom - r.top
        );
        let mut wakes = Vec::with_capacity(512);
        let mut paints = Vec::<Duration>::with_capacity(512);
        let mut inputs = Vec::with_capacity(STEPS);
        let mut in_flight = [false; STEPS];
        let mut moved = [false; STEPS];
        let mut position = 0.;
        let (mut fallback, mut dispatches) = (0, 0);
        let (mut idle_wakes, mut idle_paints) = (0, 0);
        let mut idle = None;
        let start = Instant::now();
        // The timer drives input only. The real one-shot clock owns all frames.
        if unsafe { SetTimer(Some(hwnd), STEP, 86, None) } == 0 {
            return Err("无法启动输入计时器".into());
        }
        loop {
            let mut msg = MSG::default();
            if unsafe { GetMessageW(&mut msg, Some(hwnd), 0, 0) }.0 <= 0 {
                return Err("采样窗口提前退出".into());
            }
            let t = Instant::now();
            if t.duration_since(start) > Duration::from_secs(6) {
                return Err(format!("{name} 采样超时，输入数 {}", inputs.len()));
            }
            if msg.hwnd == hwnd && msg.message == WM_TIMER {
                if msg.wParam.0 == IDLE {
                    unsafe { KillTimer(Some(hwnd), IDLE) }.map_err(error)?;
                    break;
                }
                if msg.wParam.0 == STEP {
                    if inputs.is_empty() && running() {
                        continue; // Let the settings page transition finish first.
                    }
                    if inputs.len() < STEPS {
                        (in_flight[inputs.len()], position) = marker();
                        let before = Instant::now();
                        input(inputs.len());
                        inputs.push(before.elapsed());
                    } else if !running() {
                        unsafe { KillTimer(Some(hwnd), STEP) }.map_err(error)?;
                        idle = Some(Instant::now());
                        if unsafe { SetTimer(Some(hwnd), IDLE, 300, None) } == 0 {
                            return Err("无法启动空闲计时器".into());
                        }
                    }
                    continue;
                }
            }
            let wake = msg.hwnd == hwnd && Controls::frame_message(msg.message, msg.wParam);
            let paint = msg.message == WM_PAINT;
            let before = Instant::now();
            unsafe { DispatchMessageW(&msg) };
            if inputs.is_empty() {
                continue;
            }
            if idle.is_some() {
                idle_wakes += usize::from(wake);
                idle_paints += usize::from(paint);
            } else if wake {
                wakes.push(t);
                fallback += usize::from(msg.message == WM_TIMER);
                // Each gesture starts toward a higher value, then alternates.
                // Inertia can hide a real turnaround in the net step displacement.
                let i = inputs.len() - 1;
                let next = marker().1;
                moved[i] |= if i % 2 == 0 {
                    next > position
                } else {
                    next < position
                };
                position = next;
            } else if paint && !wakes.is_empty() {
                // Parent and child WM_PAINTs between consecutive wakes form one group.
                let cost = before.elapsed();
                paints.resize(wakes.len(), Duration::ZERO);
                paints[wakes.len() - 1] += cost;
                dispatches += 1;
            }
        }
        let idle_ms = idle.unwrap().elapsed().as_millis();
        let gaps: Vec<_> = wakes.windows(2).map(|a| a[1] - a[0]).collect();
        paints.retain(|d| !d.is_zero());
        if gaps.is_empty() || paints.is_empty() {
            return Err(format!(
                "{name} 样本不足：唤醒 {} 次，重绘 {dispatches} 次",
                wakes.len()
            ));
        }
        let reversals = (1..STEPS)
            .filter(|&i| in_flight[i] && moved[i - 1] && moved[i])
            .count();
        let late = gaps
            .iter()
            .filter(|dt| dt.as_nanos() * u128::from(hz) > 1_500_000_000)
            .count();
        println!(
            "reversals={reversals}/{} clock_wakes={} fallback_wakes={fallback} gaps_over_1.5_periods={late} wm_paints={dispatches} idle_ms={idle_ms} idle_wakes={idle_wakes} idle_paints={idle_paints}",
            STEPS - 1,
            wakes.len()
        );
        stats("clock_gap", gaps);
        stats("wm_paint_group", paints);
        stats("direct_input", inputs);
        Ok(())
    }
}
