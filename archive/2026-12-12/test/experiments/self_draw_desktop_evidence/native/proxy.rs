use super::*;
use std::io::Write;

const PRINT_SIZE: (i32, i32) = (850, 640);
const VISIBLE_SIZE: (i32, i32) = (240, 1210);
const BASE: u32 = 0x00403020; // Win32 COLORREF for RGB(32,48,64)

struct Proxy {
    parent: HWND,
    browser: Option<IExplorerBrowser>,
    font: HFONT,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        unsafe {
            if let Some(browser) = &self.browser {
                let _ = browser.Destroy();
            }
            let _ = DestroyWindow(self.parent);
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
        }
    }
}

unsafe extern "system" fn parent_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, message, wp, lp) }
}

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> LRESULT {
    // All uses involving local pointers, input or mutation are on verified own HWNDs.
    assert!(
        check_own(hwnd).is_ok(),
        "Refusing to send a message to a foreign HWND"
    );
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))) }
}

fn font_from_desktop() -> Result<LOGFONTW> {
    unsafe {
        let real = desktop()?.0.GetWindow()?;
        let list = FindWindowExW(Some(real), None, w!("SysListView32"), None)?;
        let mut handle = 0;
        let ok = SendMessageTimeoutW(
            list,
            WM_GETFONT,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut handle),
        );
        if ok.0 == 0 {
            return Err("Cannot read the desktop HFONT".into());
        }
        let mut font = LOGFONTW::default();
        if GetObjectW(
            HGDIOBJ(handle as *mut _),
            std::mem::size_of::<LOGFONTW>() as i32,
            Some((&mut font as *mut LOGFONTW).cast()),
        ) == 0
        {
            return Err("Cannot read desktop LOGFONTW".into());
        }
        Ok(font)
    }
}

pub(super) fn run_proxy(root: &Path, output: &Path, visible: bool) -> Result<()> {
    let root = root.canonicalize()?;
    let allowed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../test/output/self-draw-desktop")
        .canonicalize()?;
    if root.parent() != Some(allowed.as_path())
        || std::fs::read(root.join(MARKER))? != b"self-draw-desktop-fixture-v1"
    {
        return Err("Only generated self-draw desktop fixtures are permitted".into());
    }
    let (_, desktop_view) = unsafe { desktop()? };
    let (mode, icon_size) = unsafe { shell_size(&desktop_view)? };
    let font = font_from_desktop()?;
    let size = if visible { VISIBLE_SIZE } else { PRINT_SIZE };
    let class = w!("SelfDrawNativeEvidenceHost");
    let (host, list, view) = unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(parent_proc),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err("Register supplementary Shell fixture window failed".into());
        }
        let parent = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("原生 Shell 图标证据代理"),
            WS_POPUP,
            -30000,
            -30000,
            size.0,
            size.1,
            None,
            None,
            Some(instance),
            None,
        )?;
        let mut host = Proxy {
            parent,
            browser: None,
            font: HFONT::default(),
        };
        let browser: IExplorerBrowser =
            CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)?;
        host.browser = Some(browser.clone());
        browser.SetOptions(EBO_NOBORDER | EBO_NOTRAVELLOG | EBO_NOPERSISTVIEWSTATE)?;
        browser.Initialize(
            parent,
            &RECT {
                left: 0,
                top: 0,
                right: size.0,
                bottom: size.1,
            },
            Some(&FOLDERSETTINGS {
                ViewMode: FVM_ICON.0 as u32,
                fFlags: (FWF_DESKTOP
                    | FWF_NOSCROLL
                    | FWF_NOWEBVIEW
                    | FWF_NOBROWSERVIEWSTATE
                    | FWF_NOCLIENTEDGE)
                    .0 as u32,
            }),
        )?;
        let path: Vec<u16> = root
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
        browser.BrowseToObject(&item, 0)?;
        let until = Instant::now() + Duration::from_secs(5);
        let view = loop {
            pump(40);
            if let Ok(view) = browser.GetCurrentView::<IFolderView2>()
                && view.ItemCount(SVGIO_ALLVIEW)? >= 8
            {
                break view;
            }
            if Instant::now() > until {
                return Err("Shell fixture enumeration timed out".into());
            }
        };
        let shell: IShellView = view.cast()?;
        let window = shell.GetWindow()?;
        let list = FindWindowExW(Some(window), None, w!("SysListView32"), None)?;
        check_own(parent)?;
        check_own(window)?;
        check_own(list)?;
        view.SetCurrentFolderFlags((FWF_AUTOARRANGE | FWF_SNAPTOGRID).0 as u32, 0)?;
        view.SetViewModeAndIconSize(mode, icon_size)?;
        host.font = CreateFontIndirectW(&font);
        if host.font.is_invalid() {
            return Err("Cannot reproduce native font".into());
        }
        if visible {
            // Same 144-DPI display as the preview without covering its left crop.
            SetWindowPos(
                parent,
                Some(HWND_TOPMOST),
                500,
                75,
                size.0,
                size.1,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        let _ = ShowWindow(parent, SW_SHOWNOACTIVATE);
        (host, list, view)
    };
    send(list, WM_SETFONT, host.font.0 as usize, 1);
    send(list, LVM_SETBKCOLOR, 0, BASE as isize);
    send(list, LVM_SETTEXTCOLOR, 0, 0x00ffffff);
    send(list, LVM_SETTEXTBKCOLOR, 0, -1);
    let mask = LVS_EX_DOUBLEBUFFER | LVS_EX_TRANSPARENTSHADOWTEXT | LVS_EX_LABELTIP;
    send(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        mask as usize,
        mask as isize,
    );
    let mut real_spacing = POINT::default();
    unsafe {
        desktop_view.GetSpacing(&mut real_spacing)?;
    }
    send(
        list,
        LVM_SETICONSPACING,
        0,
        coords(real_spacing.x, real_spacing.y),
    );
    pump(700);
    let count = unsafe { view.ItemCount(SVGIO_ALLVIEW)? };
    let folder: IShellFolder = unsafe { view.GetFolder()? };
    let mut members = Vec::new();
    for index in 0..count {
        let pidl = Pidl(unsafe { view.Item(index)? });
        let child = unsafe { SHCreateItemWithParent::<_, IShellItem>(None, &folder, pidl.0)? };
        let name = unsafe { child.GetDisplayName(SIGDN_NORMALDISPLAY)? };
        let text = unsafe { name.to_string() };
        unsafe { CoTaskMemFree(Some(name.0.cast())) };
        let name = text?;
        let p = if name == MARKER {
            if visible {
                POINT { x: 200, y: 1050 }
            } else {
                POINT { x: 760, y: 560 }
            }
        } else {
            let rank = name
                .get(..2)
                .and_then(|s| s.parse::<i32>().ok())
                .filter(|i| (1..=8).contains(i))
                .ok_or_else(|| format!("Unexpected Shell item in fixture: {name}"))?
                - 1;
            if visible {
                POINT {
                    x: 20,
                    y: 2 + rank * real_spacing.y,
                }
            } else {
                POINT {
                    x: 20 + (rank % 4) * real_spacing.x,
                    y: 2 + (rank / 4) * real_spacing.y,
                }
            }
        };
        unsafe {
            view.SelectAndPositionItems(
                1,
                &pidl.0.cast_const(),
                Some(&p),
                SVSI_POSITIONITEM.0 as u32,
            )?;
        }
        if name != MARKER {
            members.push((name, index));
        }
    }
    members.sort();
    if members.len() != 8 {
        return Err(format!("Expected 8 fixture items, got {members:?}").into());
    }
    pump(if visible { 1800 } else { 350 });
    let mut items = Vec::new();
    for (name, index) in &members {
        let icon = bounds(list, *index, LVIR_ICON)?;
        let label = bounds(list, *index, LVIR_LABEL)?;
        let all = bounds(list, *index, LVIR_BOUNDS)?;
        let hit_x = (icon.left + icon.right) / 2;
        let hit_vertical: Vec<_> = (icon.bottom - 4..label.top + 4)
            .map(|y| {
                let mut hit = LVHITTESTINFO {
                    pt: POINT { x: hit_x, y },
                    ..Default::default()
                };
                send(
                    list,
                    LVM_HITTEST,
                    0,
                    (&mut hit as *mut LVHITTESTINFO) as isize,
                );
                json!([y, hit.iItem, hit.flags.0])
            })
            .collect();
        items.push(json!({"name":name,"index":index,"icon":rect(icon),"label":rect(label),"bounds":rect(all),"icon_label_hit_flags":hit_vertical}));
    }
    let img = HIMAGELIST(send(list, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0).0);
    let (mut iw, mut ih) = (0, 0);
    let _ = unsafe { ImageList_GetIconSize(img, Some(&mut iw), Some(&mut ih)) };
    let parent = output.parent().ok_or("Need parent for output and images")?;
    let normal_backdrop = print(list, &parent.join("native-normal.bmp"), visible)?;
    let input = exercise(list, &members, parent, visible)?;
    let mut spacing = POINT::default();
    unsafe {
        view.GetSpacing(&mut spacing)?;
    }
    let (view_mode, view_size) = unsafe { shell_size(&view)? };
    let data = json!({"scope":"own process IExplorerBrowser, FWF_DESKTOP large-icon list view; no input sent to real desktop", "window":{"dpi":unsafe{GetDpiForWindow(list)},"spacing_px":[spacing.x,spacing.y],"icon_size_shell":view_size,"image_list_size_px":[iw,ih],"view_mode":view_mode.0,"matte_rgb":normal_backdrop,"capture":if visible {"physical window pixels, no rescale"}else{"WM_PRINT to physical-pixel DIB, no rescale"} }, "items":items, "input":input});
    write_json(output, &data)?;
    Ok(())
}

fn bounds(list: HWND, index: i32, field: u32) -> Result<RECT> {
    let mut r = RECT {
        left: field as i32,
        ..Default::default()
    };
    if send(
        list,
        LVM_GETITEMRECT,
        index as usize,
        (&mut r as *mut RECT) as isize,
    )
    .0 == 0
    {
        return Err("Cannot read fixture item rectangle".into());
    }
    Ok(r)
}

fn rect(r: RECT) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}

fn coords(x: i32, y: i32) -> isize {
    (((x as u32) & 0xffff) | ((y as u32) << 16)) as isize
}

struct Bitmap(HDC, HBITMAP, HGDIOBJ);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.0, self.2);
            let _ = DeleteObject(self.1.into());
            let _ = DeleteDC(self.0);
        }
    }
}

fn print(list: HWND, path: &Path, visible: bool) -> Result<[u8; 3]> {
    unsafe {
        let mut r = RECT::default();
        GetClientRect(list, &mut r)?;
        let (w, h) = (r.right, r.bottom);
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("Cannot allocate memory DC".into());
        }
        let dib_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(dc), &dib_info, DIB_RGB_COLORS, &mut bits, None, 0)
        {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(dc);
                return Err(e.into());
            }
        };
        let _surface = Bitmap(dc, bitmap, SelectObject(dc, bitmap.into()));
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize);
        pixels.fill(0xff203040);
        if visible {
            let mut origin = POINT::default();
            if !ClientToScreen(list, &mut origin).as_bool() {
                return Err("No native proxy screen origin".into());
            }
            let root = GetAncestor(list, GA_ROOT);
            check_own(root)?;
            for dy in (1..h).step_by(32) {
                for dx in (1..w).step_by(32) {
                    if GetAncestor(
                        WindowFromPoint(POINT {
                            x: origin.x + dx,
                            y: origin.y + dy,
                        }),
                        GA_ROOT,
                    ) != root
                    {
                        return Err(
                            "Proxy window occluded; refusing to capture foreign windows".into()
                        );
                    }
                }
            }
            let source = GetDC(Some(list));
            if source.is_invalid() {
                return Err("No native proxy display DC".into());
            }
            let copy = BitBlt(dc, 0, 0, w, h, Some(source), 0, 0, SRCCOPY);
            let _ = ReleaseDC(Some(list), source);
            copy?;
        } else {
            send(
                list,
                WM_PRINT,
                dc.0 as usize,
                (PRF_CLIENT | PRF_ERASEBKGND) as isize,
            );
        }
        let _ = GdiFlush();
        let n = (w * h * 4) as u32;
        let mut out = std::fs::File::create(path)?;
        out.write_all(b"BM")?;
        out.write_all(&(54 + n).to_le_bytes())?;
        out.write_all(&0u32.to_le_bytes())?;
        out.write_all(&54u32.to_le_bytes())?;
        out.write_all(&40u32.to_le_bytes())?;
        out.write_all(&w.to_le_bytes())?;
        out.write_all(&(-h).to_le_bytes())?;
        out.write_all(&1u16.to_le_bytes())?;
        out.write_all(&32u16.to_le_bytes())?;
        out.write_all(&[0u8; 24])?;
        out.write_all(std::slice::from_raw_parts(bits.cast::<u8>(), n as usize))?;
        let pixel = pixels[(w * h - 1) as usize];
        Ok([(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8])
    }
}

fn exercise(list: HWND, items: &[(String, i32)], output: &Path, visible: bool) -> Result<Value> {
    let icon_point = |rank: usize| -> Result<isize> {
        let r = bounds(list, items[rank].1, LVIR_ICON)?;
        Ok(coords((r.left + r.right) / 2, (r.top + r.bottom) / 2))
    };
    let read = || -> Value {
        let mut names = Vec::new();
        let mut focus = None;
        for (name, index) in items {
            let state = send(
                list,
                LVM_GETITEMSTATE,
                *index as usize,
                (LVIS_SELECTED.0 | LVIS_FOCUSED.0) as isize,
            )
            .0 as u32;
            if state & LVIS_SELECTED.0 != 0 {
                names.push(name);
            }
            if state & LVIS_FOCUSED.0 != 0 {
                focus = Some(name);
            }
        }
        json!({"selected":names,"focus":focus,"anchor_index":send(list,LVM_GETSELECTIONMARK,0,0).0,"list_has_keyboard_focus":unsafe{GetFocus()}==list})
    };
    let mut state = Vec::new();
    let record = |state: &mut Vec<Value>, name: &str| {
        state.push(json!({"step":name,"state":read()}));
    };
    let click = |point: isize, mods: usize| -> Result<()> {
        // Post both sides first: ListView's native drag-detect may pump the up
        // message from within the down handler. No desktop-wide key injection.
        unsafe {
            PostMessageW(Some(list), WM_LBUTTONDOWN, WPARAM(1 | mods), LPARAM(point))?;
            PostMessageW(Some(list), WM_LBUTTONUP, WPARAM(mods), LPARAM(point))?;
        }
        pump(100);
        Ok(())
    };
    let a = icon_point(0)?;
    let c = icon_point(2)?;
    let d = icon_point(3)?;
    let g = icon_point(6)?;
    click(a, 0)?;
    record(&mut state, "plain click A");
    click(c, 8)?;
    record(&mut state, "Ctrl click C");
    click(c, 8)?;
    record(&mut state, "Ctrl click already selected C");
    click(g, 4)?;
    record(&mut state, "Shift click G after A/C/C");

    click(a, 0)?;
    let _ = unsafe { SetFocus(Some(list)) };
    pump(100);
    record(&mut state, "selection and list focus requested for capture");
    print(list, &output.join("native-selected.bmp"), visible)?;

    let parent = unsafe { GetAncestor(list, GA_ROOT) };
    check_own(parent)?;
    let _ = unsafe { SetFocus(Some(parent)) };
    pump(100);
    record(&mut state, "focus transferred to own parent");
    print(list, &output.join("native-unfocused.bmp"), visible)?;

    send(list, LVM_SETHOTITEM, items[0].1 as usize, 0);
    pump(100);
    print(list, &output.join("native-hotitem.bmp"), visible)?;
    send(list, LVM_SETHOTITEM, usize::MAX, 0);
    let index = items[3].1;
    let compact = bounds(list, index, LVIR_LABEL)?;
    click(d, 0)?;
    let _ = unsafe { SetFocus(Some(list)) };
    pump(100);
    let selected = bounds(list, index, LVIR_LABEL)?;
    record(&mut state, "long label item selected");
    print(list, &output.join("native-long-selected.bmp"), visible)?;
    let edit = HWND(send(list, LVM_EDITLABELW, index as usize, 0).0 as *mut _);
    check_own(edit)?;
    let mut r = RECT::default();
    unsafe {
        GetWindowRect(edit, &mut r)?;
        MapWindowPoints(
            None,
            Some(list),
            std::slice::from_raw_parts_mut((&mut r as *mut RECT).cast::<POINT>(), 2),
        );
    }
    let selection = send(edit, EM_GETSEL, 0, 0).0 as u32;
    let style = unsafe { GetWindowLongW(edit, GWL_STYLE) };
    print(edit, &output.join("native-inline-edit.bmp"), false)?;
    send(list, LVM_CANCELEDITLABEL, 0, 0);
    let short_index = items[0].1;
    click(a, 0)?;
    let short = HWND(send(list, LVM_EDITLABELW, short_index as usize, 0).0 as *mut _);
    check_own(short)?;
    let mut sr = RECT::default();
    unsafe {
        GetWindowRect(short, &mut sr)?;
    }
    let extent = |text: &str| unsafe {
        let dc = GetDC(Some(short));
        let old = SelectObject(dc, HGDIOBJ(send(short, WM_GETFONT, 0, 0).0 as *mut _));
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &text.encode_utf16().collect::<Vec<_>>(), &mut size);
        SelectObject(dc, old);
        ReleaseDC(Some(short), dc);
        size.cx
    };
    let short_label = bounds(list, short_index, LVIR_LABEL)?;
    let glyphs = [extent(&items[0].0), extent("A")];
    send(list, LVM_CANCELEDITLABEL, 0, 0);
    Ok(
        json!({"short_edit":{"name":items[0].0,"width":sr.right-sr.left,"label":rect(short_label),"glyph_widths":glyphs,"height":sr.bottom-sr.top},"label_edit":{"name":items[3].0,"compact":rect(compact),"selected":rect(selected),"edit":rect(r),"selection":[selection & 65535, selection >> 16],"style":style},"events":state,"method":"fixture-owned window message pairs; not OS pointer input; no global keyboard state change"}),
    )
}
