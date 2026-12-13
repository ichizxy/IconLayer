//! Visible native Shell fixture; all drawing/hooks remain in this process.
use super::{
    Result, capture,
    host::{self, Host, Pidl},
    suppression::Hook,
};
use std::{
    cell::Cell,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Controls::*, Shell::*, WindowsAndMessaging::*},
};

pub fn run(check: bool) -> Result<()> {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_millis();
    let output = PathBuf::from(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join(format!("test/output/native-fence-preview-{stamp}"));
    let fixture = output.join("fixture");
    std::fs::create_dir_all(&fixture)?;
    std::fs::write(
        fixture.join("项目说明.txt"),
        "围栏测试文件：图标由 Windows Shell 绘制。\n",
    )?;
    std::fs::create_dir(fixture.join("项目资料"))?;
    std::fs::write(fixture.join("框外文件.txt"), "这是框外的测试项目。\n")?;
    let before = host::desktop_snapshot()?;
    let host = Host::new(&fixture)?;
    let background = Background::new()?;
    let hook = Hook::install(host.window, host.list, -1)?;
    hook.state.preview_background.set(background.dc.0 as isize);
    unsafe {
        SendMessageW(
            host.list,
            LVM_SETBKCOLOR,
            None,
            Some(LPARAM(CLR_NONE as isize)),
        );
        SendMessageW(
            host.list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            Some(WPARAM(
                (LVS_EX_TRANSPARENTBKGND | LVS_EX_DOUBLEBUFFER) as usize,
            )),
            Some(LPARAM(
                (LVS_EX_TRANSPARENTBKGND | LVS_EX_DOUBLEBUFFER) as isize,
            )),
        );
        host.view.SetViewModeAndIconSize(FVM_ICON, 48)?;
    }
    host::pump(300);
    let folder: IShellFolder = unsafe { host.view.GetFolder()? };
    let mut inside = 0;
    let mut layout = Vec::new();
    for i in 0..unsafe { host.view.ItemCount(SVGIO_ALLVIEW)? } {
        let pidl = Pidl(unsafe { host.view.Item(i)? });
        let item: IShellItem = unsafe { SHCreateItemWithParent(None, &folder, pidl.0)? };
        let name = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY)? };
        let text = unsafe { name.to_string() };
        unsafe {
            windows::Win32::System::Com::CoTaskMemFree(Some(name.0.cast()));
        }
        let text = text?;
        let point = if text.starts_with("框外文件") {
            POINT { x: 490, y: 174 }
        } else {
            let p = POINT {
                x: 90 + inside * 140,
                y: 174,
            };
            inside += 1;
            p
        };
        host.position(&pidl, point)?;
        let actual = unsafe { host.view.GetItemPosition(pidl.0)? };
        layout.push(serde_json::json!({"name":text,"position":[actual.x,actual.y]}));
    }
    let close = Close::install(host.parent)?;
    unsafe {
        SetWindowTextW(
            host.parent,
            windows::core::w!("原生围栏效果测试 — 测试文件，可直接关闭"),
        )?;
        SetWindowLongPtrW(host.parent, GWL_EXSTYLE, WS_EX_APPWINDOW.0 as isize);
        SetWindowLongPtrW(
            host.parent,
            GWL_STYLE,
            (WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX).0 as isize,
        );
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: 640,
            bottom: 440,
        };
        AdjustWindowRectEx(
            &mut bounds,
            WINDOW_STYLE((WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX).0),
            false,
            WS_EX_APPWINDOW,
        )?;
        let mut work = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut work as *mut RECT).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        SetWindowPos(
            host.parent,
            None,
            work.left + (work.right - work.left - width) / 2,
            work.top + (work.bottom - work.top - height) / 2,
            width,
            height,
            SWP_NOZORDER | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        )?;
        let _ = ShowWindow(host.parent, SW_SHOW);
        let _ = SetForegroundWindow(host.parent);
        let _ = RedrawWindow(
            Some(host.parent),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
    host::pump(300);
    let picture = capture::print(host.list, &output.join("preview.bmp"))?;
    let icon_colors: Vec<_> = (0..3)
        .map(|i| capture::rect(host.list, i).map(|r| picture.colors(r)))
        .collect::<Result<_>>()?;
    let visible =
        unsafe { IsWindowVisible(host.parent).as_bool() && IsWindowVisible(host.list).as_bool() };
    if !visible || inside != 2 || icon_colors.iter().any(|n| *n < 4) {
        return Err("Visible native preview did not render three actual Shell items".into());
    }
    std::fs::write(
        output.join("ready.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "pid":std::process::id(), "window":host.parent.0 as usize, "visible":visible,
            "native_items":3,"inside_items":inside,"layout":layout,"icon_colors":icon_colors,
            "fixture":fixture,"image":output.join("preview.bmp"),"real_desktop_unchanged_before_interaction":before == host::desktop_snapshot()?,
            "scope":"visible own-process Shell view; sample backdrop with alpha-blended fence; not actual desktop wallpaper",
            "auto_close_seconds":if check { 2 } else { 600 }
        }))?,
    )?;
    println!("{}", output.join("ready.json").display());
    if check {
        host::pump(200);
        // Exercise the same system command as the caption close button, rather
        // than merely waiting for the automatic timeout.
        unsafe {
            SendMessageW(
                host.parent,
                WM_SYSCOMMAND,
                Some(WPARAM(SC_CLOSE as usize)),
                None,
            );
        }
        if !close.closed.get() {
            return Err("System close command was not handled".into());
        }
    }
    let deadline = Instant::now() + Duration::from_secs(if check { 2 } else { 600 });
    while !close.closed.get() && Instant::now() < deadline {
        host::pump(30);
    }
    drop(close);
    drop(hook);
    drop(host);
    host::pump(200);
    std::fs::write(
        output.join("closed.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "closed":true, "desktop_snapshot_equal":before == host::desktop_snapshot()?,
            "note":"User may interact with the real desktop during preview; no automatic rollback."
        }))?,
    )?;
    Ok(())
}

struct Close {
    window: HWND,
    closed: Box<Cell<bool>>,
}
impl Close {
    fn install(window: HWND) -> Result<Self> {
        host::own(window)?;
        let value = Self {
            window,
            closed: Box::new(Cell::new(false)),
        };
        if !unsafe {
            SetWindowSubclass(
                window,
                Some(close_proc),
                0xdec3,
                &*value.closed as *const Cell<bool> as usize,
            )
        }
        .as_bool()
        {
            return Err("Unable to install preview close handler".into());
        }
        Ok(value)
    }
}
impl Drop for Close {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.window, Some(close_proc), 0xdec3);
        }
    }
}
unsafe extern "system" fn close_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_CLOSE || (msg == WM_SYSCOMMAND && wp.0 as u32 & 0xfff0 == SC_CLOSE) {
            (*(data as *const Cell<bool>)).set(true);
            let _ = ShowWindow(hwnd, SW_HIDE);
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

// Render this once into a cached background, supplied via WM_PRINTCLIENT.
pub unsafe fn paint(dc: HDC) {
    unsafe {
        let saved = SaveDC(dc);
        for y in 0..440 {
            let t = y as u32;
            let color = COLORREF((38 + t / 24) | ((60 + t / 16) << 8) | ((92 + t / 10) << 16));
            let brush = CreateSolidBrush(color);
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: y,
                    right: 640,
                    bottom: y + 1,
                },
                brush,
            );
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
        // A real constant-alpha blend onto the fixture background, not a claim
        // of composition/transparency over the user's live wallpaper.
        let memory = CreateCompatibleDC(Some(dc));
        let bitmap = CreateCompatibleBitmap(dc, 1, 1);
        if !memory.is_invalid() && !bitmap.is_invalid() {
            let old = SelectObject(memory, HGDIOBJ(bitmap.0));
            let brush = CreateSolidBrush(COLORREF(0x00e9d6c0));
            FillRect(
                memory,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 1,
                    bottom: 1,
                },
                brush,
            );
            let _ = DeleteObject(HGDIOBJ(brush.0));
            let clip = CreateRoundRectRgn(40, 108, 408, 340, 20, 20);
            ExtSelectClipRgn(dc, Some(clip), RGN_AND);
            let _ = GdiAlphaBlend(
                dc,
                40,
                108,
                368,
                232,
                memory,
                0,
                0,
                1,
                1,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 75,
                    AlphaFormat: 0,
                },
            );
            let _ = DeleteObject(HGDIOBJ(clip.0));
            SelectObject(memory, old);
        }
        if !bitmap.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
        }
        if !memory.is_invalid() {
            let _ = DeleteDC(memory);
        }
        let _ = RestoreDC(dc, saved);
        let saved = SaveDC(dc);
        SetBkMode(dc, TRANSPARENT);
        SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
        SetTextColor(dc, COLORREF(0x00ffffff));
        text(dc, "原生图标 + 围栏背景", 32, 24, 600, 54);
        SetTextColor(dc, COLORREF(0x00e4d6c8));
        text(
            dc,
            "测试底图 · 框内外都由 Windows 绘制图标",
            32,
            57,
            610,
            83,
        );
        SetTextColor(dc, COLORREF(0x00ffffff));
        text(dc, "项目文件  /  2 项", 60, 124, 380, 151);
        text(dc, "围栏外", 462, 124, 620, 151);
        SetTextColor(dc, COLORREF(0x00e4d6c8));
        text(
            dc,
            "可单击、框选、右键对比；标题栏 × 关闭预览",
            32,
            369,
            620,
            397,
        );
        text(
            dc,
            "仅展示分组效果，未接入真实壁纸、折叠和滚动",
            32,
            400,
            620,
            427,
        );
        let _ = RestoreDC(dc, saved);
    }
}

struct Background {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}
impl Background {
    fn new() -> Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err("Background DC allocation failed".into());
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 640,
                    biHeight: -440,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                Ok(bitmap) => bitmap,
                Err(e) => {
                    let _ = DeleteDC(dc);
                    return Err(e.into());
                }
            };
            let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
            let background = Self {
                dc,
                bitmap,
                previous,
            };
            paint(dc);
            Ok(background)
        }
    }
}
impl Drop for Background {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}
unsafe fn text(dc: HDC, value: &str, left: i32, top: i32, right: i32, bottom: i32) {
    let mut words: Vec<u16> = value.encode_utf16().collect();
    unsafe {
        DrawTextW(
            dc,
            &mut words,
            &mut RECT {
                left,
                top,
                right,
                bottom,
            },
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }
}
