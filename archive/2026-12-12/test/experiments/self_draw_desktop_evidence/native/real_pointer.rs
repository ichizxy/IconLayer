//! Physical-desktop input pipeline, using Win32 SendInput (not posted messages
//! and not a hardware mouse). Execute only in an explicitly reserved session.
use super::*;

fn cursor() -> Result<POINT> {
    let mut p = POINT::default();
    unsafe {
        GetCursorPos(&mut p)?;
    }
    Ok(p)
}

fn inject(input: INPUT) -> Result<()> {
    if unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) } != 1 {
        return Err("Win32 did not accept the planned SendInput event".into());
    }
    Ok(())
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32) -> Result<()> {
    inject(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0x4445_534B,
            },
        },
    })
}

fn normalize(value: i32, start: i32, extent: i32) -> Result<i32> {
    if extent < 1 || !(start..start + extent).contains(&value) {
        return Err("Point outside virtual desktop".into());
    }
    Ok(
        (((value - start) as i64 * 65536 + i64::from(extent) / 2) / i64::from(extent)).min(65535)
            as i32,
    )
}

struct Pointer<'a> {
    live: &'a Live,
    band: RECT,
    origin: POINT,
    previous: POINT,
    buttons_down: bool,
    restored: bool,
}
impl Pointer<'_> {
    fn check(&self) -> Result<()> {
        if cursor()? != self.previous {
            return Err("Another input moved the cursor; no more test gestures".into());
        }
        if !self.live.exposed(self.band) {
            return Err("A tested desktop area is now occluded".into());
        }
        Ok(())
    }
    fn move_to(&mut self, p: POINT) -> Result<()> {
        self.check()?;
        if !(self.band.left..self.band.right).contains(&p.x)
            || !(self.band.top..self.band.bottom).contains(&p.y)
        {
            return Err("Refusing move outside the verified fixture band".into());
        }
        let expected = self.live.screen(p);
        let v = |i| unsafe { GetSystemMetrics(i) };
        let x = normalize(expected.x, v(SM_XVIRTUALSCREEN), v(SM_CXVIRTUALSCREEN))?;
        let y = normalize(expected.y, v(SM_YVIRTUALSCREEN), v(SM_CYVIRTUALSCREEN))?;
        mouse(
            MOUSEEVENTF_ABSOLUTE
                | MOUSEEVENTF_VIRTUALDESK
                | MOUSEEVENTF_MOVE
                | MOUSEEVENTF_MOVE_NOCOALESCE,
            x,
            y,
        )?;
        pump(20);
        let actual = cursor()?;
        if (actual.x - expected.x).abs() > 1 || (actual.y - expected.y).abs() > 1 {
            return Err("System cursor did not reach the expected physical point".into());
        }
        self.previous = actual;
        Ok(())
    }
    fn left(&mut self, pressed: bool) -> Result<()> {
        self.check()?;
        mouse(
            if pressed {
                MOUSEEVENTF_LEFTDOWN
            } else {
                MOUSEEVENTF_LEFTUP
            },
            0,
            0,
        )?;
        self.buttons_down = pressed;
        Ok(())
    }
    fn restore(&mut self) -> Result<()> {
        if self.buttons_down {
            mouse(MOUSEEVENTF_LEFTUP, 0, 0)?;
            self.buttons_down = false;
        }
        if cursor()? != self.previous {
            return Err("Cursor moved independently; leaving it at the new user's position".into());
        }
        unsafe {
            SetCursorPos(self.origin.x, self.origin.y)?;
        }
        self.restored = cursor()? == self.origin;
        if !self.restored {
            return Err("Cursor restoration could not be verified".into());
        }
        Ok(())
    }
}
impl Drop for Pointer<'_> {
    fn drop(&mut self) {
        if !self.restored {
            let _ = self.restore();
        }
    }
}

fn right_key(l: &Live) -> Result<()> {
    if l.gui()?.hwndFocus != l.list || !desktop_foreground(l) {
        return Err(
            "Actual foreground keyboard focus is not the desktop list; not sending Right".into(),
        );
    }
    for flags in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] {
        inject(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_RIGHT,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0x4445_534B,
                },
            },
        })?;
    }
    Ok(())
}

fn desktop_foreground(l: &Live) -> bool {
    unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) == GetAncestor(l.list, GA_ROOT) }
}

fn no_buttons() -> Result<()> {
    for key in [
        VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_SHIFT, VK_CONTROL, VK_MENU,
    ] {
        if unsafe { GetAsyncKeyState(key.0 as i32) } < 0 {
            return Err("A mouse button or modifier is down".into());
        }
    }
    Ok(())
}

pub(super) fn quiet(l: &Live) -> Result<()> {
    let initial = cursor()?;
    for _ in 0..8 {
        no_buttons()?;
        if !desktop_foreground(l) {
            return Err("Desktop is exposed but is not the foreground window".into());
        }
        pump(100);
        if cursor()? != initial {
            return Err("Cursor is not stationary in the reserved test interval".into());
        }
    }
    no_buttons()
}

pub(super) fn run(
    l: &Live,
    paths: &[String; 3],
    band: RECT,
    slots: [POINT; 3],
    out: &Path,
) -> Result<Value> {
    no_buttons()?;
    let old = cursor()?;
    let mut p = Pointer {
        live: l,
        band,
        origin: old,
        previous: old,
        buttons_down: false,
        restored: false,
    };
    let mut evidence = Vec::new();
    let begin = Instant::now();
    let mut sample = |p: &Pointer, step| -> Result<()> {
        let t = begin.elapsed().as_millis();
        let where_now = cursor()?;
        let mut data = event(l, paths, step)?;
        data["elapsed_ms"] = json!(t);
        data["cursor_screen"] = json!(pair(where_now));
        data["cursor_is_in_fixture_band"] = json!(
            (p.band.left + l.origin.x..p.band.right + l.origin.x).contains(&where_now.x)
                && (p.band.top + l.origin.y..p.band.bottom + l.origin.y).contains(&where_now.y)
        );
        data["desktop_list_has_thread_focus"] = json!(l.gui()?.hwndFocus == l.list);
        data["desktop_foreground"] = json!(desktop_foreground(l));
        evidence.push(data);
        write_json(&out.join("pointer-steps.json"), &json!(evidence))?;
        Ok(())
    };
    let b = pt(slots[1].x + 36, slots[1].y + 30);
    p.move_to(b)?;
    p.left(true)?;
    pump(55);
    sample(&p, "seed_B_down")?;
    p.left(false)?;
    pump(115);
    sample(&p, "seed_B_up")?;
    let state = event(l, paths, "guard")?;
    if state["fixture_selection"] != json!(["B"]) || state["focus"] != "B" {
        return Err(
            "Fixture B did not acquire the required focus and selection; no marquee started".into(),
        );
    }
    let blank = pt(band.left + 12, band.top + 144);
    p.move_to(blank)?;
    p.left(true)?;
    pump(45);
    sample(&p, "blank_down")?;
    p.move_to(pt(slots[1].x + 65, band.top + 18))?;
    sample(&p, "first_wide_move")?;
    pump(135);
    sample(&p, "first_wide_without_move_135ms")?;
    pump(225);
    sample(&p, "first_wide_without_move_360ms")?;
    p.move_to(pt(slots[1].x + 63, band.top + 21))?;
    sample(&p, "second_wide_move")?;
    pump(115);
    sample(&p, "hold_second_wide_115ms")?;
    p.move_to(pt(slots[0].x + 65, band.top + 18))?;
    sample(&p, "shrink_move")?;
    pump(115);
    sample(&p, "hold_shrunk_115ms")?;
    p.left(false)?;
    pump(135);
    sample(&p, "release")?;
    right_key(l)?;
    pump(155);
    sample(&p, "physical_right_key")?;
    p.restore()?;
    let result = json!({"scope":"Actual Explorer desktop via Win32 SendInput; not posted control messages and not hardware input", "events":evidence, "start_cursor":pair(old),"restored_cursor":pair(cursor()?),"cursor_restored":p.restored,"fixture_band":rect(band)});
    write_json(&out.join("pointer-result.json"), &result)?;
    Ok(result)
}
