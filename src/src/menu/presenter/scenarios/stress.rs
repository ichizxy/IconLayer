use super::super::access;
use super::*;
use windows::Win32::System::ProcessStatus::*;

fn snapshot(opens: usize, start: Instant) -> AppResult<[usize; 5]> {
    let mut mem = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let mut handles = 0;
    let (gdi, user) = unsafe {
        let p = GetCurrentProcess();
        GetProcessMemoryInfo(p, (&raw mut mem).cast(), mem.cb).map_err(error)?;
        GetProcessHandleCount(p, &mut handles).map_err(error)?;
        (
            GetGuiResources(p, GR_GDIOBJECTS),
            GetGuiResources(p, GR_USEROBJECTS),
        )
    };
    let private = mem.PrivateUsage;
    let working = mem.WorkingSetSize;
    let ms = start.elapsed().as_millis();
    println!(
        r#"{{"check":"popup_batch","opens":{opens},"elapsed_ms":{ms},"private_bytes":{private},"working_bytes":{working},"gdi":{gdi},"user":{user},"handles":{handles}}}"#
    );
    let usage = [
        private,
        working,
        gdi as usize,
        user as usize,
        handles as usize,
    ];
    ensure!(!usage.contains(&0));
    Ok(usage)
}

fn closed(owner: HWND, hwnd: HWND) -> AppResult<()> {
    unsafe {
        ensure!(!IsWindow(Some(hwnd)).as_bool());
        ensure!(GetCapture().is_invalid() && GetFocus() == owner);
        ensure!(
            !PeekMessageW(
                &mut MSG::default(),
                None,
                access::ACTION,
                access::ACTION,
                PM_NOREMOVE
            )
            .as_bool()
        );
    }
    Ok(())
}

fn cycles(owner: HWND, at: POINT, styles: &[Style]) -> AppResult<()> {
    let rows = sample();
    let start = Instant::now();
    let mut samples = vec![];
    // First batch primes both themes, the STA and accessibility caches.
    for batch in 0..=10 {
        for i in 0..100 {
            let mut m = Session::open(owner, at, &rows, styles[i % styles.len()])?;
            let hwnd = m.stack[0].hwnd;
            ensure!(unsafe { IsWindowVisible(hwnd) }.as_bool());
            let reader = access::query(hwnd, OBJID_CLIENT).map_err(error)?;
            ensure!(m.press_key(&|| true, VK_ESCAPE)? == Break(None));
            drop(m);
            ensure!(unsafe { reader.accDoDefaultAction(&1.into()) }.is_err());
            closed(owner, hwnd)?;
        }
        samples.push(snapshot(batch * 100, start)?);
    }
    // Allow one-off cache steps but reject a persistent batch-over-batch rise.
    for field in 0..5 {
        let rises = samples
            .windows(2)
            .filter(|w| w[1][field] > w[0][field])
            .count();
        ensure!(rises < 8 || samples[10][field] <= samples[0][field]);
    }
    for (end, start) in samples[10][2..].iter().zip(&samples[0][2..]) {
        ensure!(end <= start);
    }
    Ok(())
}

fn crossing(owner: HWND, at: POINT, styles: &[Style]) -> AppResult<()> {
    let rows = ["A", "B"].map(|label| Row {
        label: label.into(),
        enabled: true,
        lazy: Some(usize::from(label == "B")),
        ..Row::default()
    });
    let start = Instant::now();
    let mut choices = Vec::new();
    for n in 0..100 {
        let from = (n / styles.len()) % 2;
        let to = 1 - from;
        let index = (n / (2 * styles.len())) % 2;
        let load = |branch| {
            let mut page = vec![
                item("Open", 2 * n + branch),
                Row {
                    enabled: false,
                    ..item("Unavailable", 999)
                },
            ];
            if index == 1 {
                page.reverse();
            }
            Ok(page)
        };
        let mut m = Session::open(owner, at, &rows, styles[n % styles.len()])?.with_loader(&load);
        let root = m.stack[0].hwnd;
        let a = center(m.stack[0].panel.layout.item(from));
        let b = center(m.stack[0].panel.layout.item(to));
        for kind in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            ensure!(m.pointer(0, kind, a)? == Continue(()));
        }
        let old = m.stack[1].hwnd;
        let stale = access::query(old, OBJID_CLIENT).map_err(error)?;
        let action = ((index + 1) as i32).into();
        let p = center(m.stack[1].panel.layout.item(index));
        for kind in [WM_MOUSEMOVE, WM_LBUTTONDOWN] {
            ensure!(m.pointer(1, kind, p)? == Continue(()));
        }
        ensure!(m.stack[1].panel.layout.selected == Some(index));
        // Release over a different HWND, then switch branches without settling.
        ensure!(m.pointer(0, WM_LBUTTONUP, b)? == Continue(()));
        for kind in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            ensure!(m.pointer(0, kind, b)? == Continue(()));
        }
        ensure!(!unsafe { IsWindow(Some(old)) }.as_bool());
        ensure!(unsafe { stale.accDoDefaultAction(&action) }.is_err());
        let child = m.stack[1].hwnd;
        let disabled = center(m.stack[1].panel.layout.item(1 - index));
        for kind in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            ensure!(m.pointer(1, kind, disabled)? == Continue(()));
        }
        let target = center(m.stack[1].panel.layout.item(index));
        ensure!(m.pointer(1, WM_MOUSEMOVE, target)? == Continue(()));
        ensure!(m.pointer(1, WM_LBUTTONDOWN, target)? == Continue(()));
        let reader = access::query(child, OBJID_CLIENT).map_err(error)?;
        let Break(Some(choice)) = m.pointer(1, WM_LBUTTONUP, target)? else {
            return Err(format!("跨分支点击未返回选择：{n}"));
        };
        ensure!(choice == 2 * n + to && !choices.contains(&choice));
        choices.push(choice);
        drop(m);
        ensure!(unsafe { reader.accDoDefaultAction(&action) }.is_err());
        closed(owner, child)?;
        closed(owner, root)?;
    }
    println!(
        r#"{{"check":"popup_crossing","scope":"presenter","clicks":100,"choices":{},"elapsed_ms":{},"status":"pass"}}"#,
        choices.len(),
        start.elapsed().as_millis()
    );
    Ok(())
}

#[test]
#[ignore = "isolated desktop; run alone for process counters"]
fn private_popup_stress() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::settings::private_session(|owner| {
        ensure!(crate::session::isolated());
        unsafe {
            let _ = ShowWindow(owner, SW_SHOWNORMAL);
            if !IsWindowVisible(owner).as_bool() {
                let _ = ShowWindow(owner, SW_SHOWNORMAL);
            }
            let _ = SetFocus(Some(owner));
        }
        ensure!(unsafe { GetFocus() } == owner);
        let work = Layout::physical()?.monitors[0].work;
        let at = POINT {
            x: work.left + 50,
            y: work.top + 50,
        };
        let styles = [Style(Mode::Builtin), Style(Mode::Custom)];
        crossing(owner, at, &styles)?;
        cycles(owner, at, &styles)?;
        println!(
            r#"{{"check":"popup_cycles","scope":"presenter","styles":["builtin","custom"],"warmup":100,"opens":1000,"status":"pass"}}"#
        );
        Ok(())
    })
}
