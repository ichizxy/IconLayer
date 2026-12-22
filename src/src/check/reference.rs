//! Isolated common-control reference; no Explorer window or desktop handles.
//! Both columns use the same Shell pixels, names, GDI font and background.
use crate::{
    AppResult, Item, fixture,
    model::{Desktop, Mods, Point, Rect},
    pixels::{Dib, Image},
    render::{Background, Canvas},
    shell::{Images, Kind},
    text,
};
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::*, WindowsAndMessaging::*},
    },
    core::w,
};

const WIDTH: i32 = 230;
const HEIGHT: i32 = 198;
const BACKGROUND: u32 = 0xff295172;

unsafe extern "system" fn owner(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NOTIFYFORMAT {
            return LRESULT(2);
        } // NFR_UNICODE
        if msg == WM_NOTIFY && l.0 != 0 && (*(l.0 as *const NMHDR)).code == LVN_GETDISPINFOW {
            let item = &mut (*(l.0 as *mut NMLVDISPINFOW)).item;
            if item.mask.contains(LVIF_TEXT) && !item.pszText.is_null() && item.cchTextMax > 0 {
                let text = if item.iItem == 0 {
                    "资料"
                } else {
                    fixture::LONG
                };
                let dest = std::slice::from_raw_parts_mut(item.pszText.0, item.cchTextMax as usize);
                for (d, s) in dest.iter_mut().zip(text.encode_utf16().chain([0])) {
                    *d = s;
                }
            }
            item.iImage = 0;
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

struct Native {
    parent: HWND,
    list: HWND,
    images: HIMAGELIST,
    _font: text::Font,
}

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

impl Native {
    fn new(icon: &Image) -> AppResult<Self> {
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES,
            })
            .ok()
            .map_err(|e| e.to_string())?;
            let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?.into();
            let class = WNDCLASSW {
                lpszClassName: w!("RustIconLayer.IsolatedList"),
                lpfnWndProc: Some(owner),
                hInstance: instance,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(windows::core::Error::from_thread().to_string());
            }
            let parent = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class.lpszClassName,
                w!(""),
                WS_POPUP,
                0,
                0,
                WIDTH,
                HEIGHT,
                None,
                None,
                Some(instance),
                None,
            )
            .map_err(|e| e.to_string())?;
            let list = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                WC_LISTVIEWW,
                w!(""),
                WINDOW_STYLE(0x56003a40),
                0,
                0,
                WIDTH,
                HEIGHT,
                Some(parent),
                None,
                Some(instance),
                None,
            )
            .map_err(|e| e.to_string())?;
            let font = text::Font::new(144)?;
            SetWindowTheme(list, w!("Explorer"), None).map_err(|e| e.to_string())?;
            let images = ImageList_Create(72, 72, ILC_COLOR32, 1, 1);
            let result = Self {
                parent,
                list,
                images,
                _font: font,
            };
            let mut dib = Dib::new(72, 72)?;
            for (i, p) in dib.pixels().iter_mut().enumerate() {
                let (x, y) = (i as i32 % 72, i as i32 / 72);
                *p = icon.data[((y * icon.h / 72) * icon.w + x * icon.w / 72) as usize];
            }
            if ImageList_Add(images, dib.unselect(), None) < 0 {
                return Err("原生图标列表初始化失败".into());
            }
            send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, 0x1c896c34);
            send(list, LVM_SETIMAGELIST, 0, images.0 as isize);
            send(list, WM_SETFONT, result._font.0.0 as usize, 1);
            send(list, LVM_SETICONSPACING, 0, 115 | (150 << 16));
            send(list, LVM_SETBKCOLOR, 0, 0x725129);
            send(list, LVM_SETTEXTBKCOLOR, 0, 0xffffffffu32 as isize);
            send(list, LVM_SETTEXTCOLOR, 0, 0xffffff);
            send(list, LVM_SETITEMCOUNT, 2, 0);
            send(
                list,
                WM_CHANGEUISTATE,
                (UIS_CLEAR | (UISF_HIDEFOCUS << 16)) as usize,
                0,
            );
            send(list, WM_SETFOCUS, 0, 0);
            Ok(result)
        }
    }

    fn capture(&self, id: usize) -> AppResult<(Image, Vec<Rect>)> {
        let item = LVITEMW {
            stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0),
            ..Default::default()
        };
        send(
            self.list,
            LVM_SETITEMSTATE,
            usize::MAX,
            (&raw const item) as isize,
        );
        let chosen = LVITEMW {
            state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0),
            ..item
        };
        send(
            self.list,
            LVM_SETITEMSTATE,
            id,
            (&raw const chosen) as isize,
        );
        let mut dib = Dib::new(WIDTH, HEIGHT)?;
        dib.pixels().fill(BACKGROUND);
        send(
            self.list,
            WM_PRINTCLIENT,
            dib.dc.0 as usize,
            PRF_CLIENT as isize,
        );
        let mut bounds = vec![];
        for i in 0..2 {
            let mut r = RECT::default();
            if send(self.list, LVM_GETITEMRECT, i, (&raw mut r) as isize) == 0 {
                return Err("原生控件未返回项目矩形".into());
            }
            bounds.push(Rect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            });
        }
        Ok((dib.image(), bounds))
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.parent);
            let _ = ImageList_Destroy(Some(self.images));
        }
    }
}

pub(super) fn compare(folder: &Item, dir: &Path) -> AppResult<()> {
    let items: Vec<_> = ["资料", fixture::LONG]
        .into_iter()
        .map(|name| Item {
            name: name.into(),
            source: folder.source.clone(),
        })
        .collect();
    let mut images = Images::new(&items, false)?;
    images.get(0, 72);
    images.get(1, 72);
    let deadline = Instant::now() + Duration::from_secs(10);
    while images.kind(1, 72).is_none() {
        if Instant::now() >= deadline {
            return Err("Shell 取图超时".into());
        }
        thread::sleep(Duration::from_millis(10));
        images.poll();
    }
    if images.kind(0, 72) != Some(Kind::Icon)
        || images.get(0, 72).data.clone() != images.get(1, 72).data
    {
        return Err("对照图像不一致".into());
    }
    let native = Native::new(images.get(0, 72))?;
    let work = Rect {
        left: 0,
        top: 0,
        right: WIDTH,
        bottom: HEIGHT,
    };
    let mut canvas = Canvas::new(work, Background::Solid(BACKGROUND))?;
    let screen = text::measure(&items, "reference".into(), work, 144, true)?;
    println!(
        "reference: SysListView32 0x56003a40/0x1c896c34, grid 115x150, icon 72, YaHei UI -18, line={}, labels={:?}",
        screen.line_px, screen.labels
    );
    let mut desktop = Desktop::new(vec![screen])?;
    let mut output = Image {
        w: WIDTH * 2,
        h: HEIGHT * 2,
        data: vec![],
    };
    let mut comparable = true;
    for id in 0..2 {
        let p = Point {
            x: 57 + 115 * id as i32,
            y: 38,
        };
        desktop.down(p, Mods::default());
        desktop.up(p);
        desktop.leave();
        let (reference, bounds) = native.capture(id)?;
        canvas.draw(&desktop, &mut images, true)?;
        let own = canvas.dib.image();
        let mut frames = desktop.frames();
        frames.sort_by_key(|f| f.id);
        let ours: Vec<_> = frames.iter().map(|f| f.bounds).collect();
        let sample = (10 * WIDTH + 10 + 115 * id as i32) as usize;
        let colors = (
            reference.data[sample] & 0xffffff,
            own.data[sample] & 0xffffff,
        );
        let mut sum = 0u64;
        for (a, b) in reference.data.iter().zip(&own.data) {
            for shift in [0, 8, 16] {
                sum += ((a >> shift) & 255u32).abs_diff((b >> shift) & 255) as u64;
            }
        }
        let mae = sum as f64 / (WIDTH * HEIGHT * 3) as f64;
        println!(
            "selected={id}: native={bounds:?} custom={ours:?}; RGB=#{:06x}/#{:06x}; mean channel error={mae:.3}",
            colors.0, colors.1
        );
        let colors_match = [0, 8, 16]
            .into_iter()
            .all(|shift| ((colors.0 >> shift) & 255u32).abs_diff((colors.1 >> shift) & 255) <= 2);
        comparable &= ours == bounds && colors_match && mae < 4.;
        for y in 0..HEIGHT as usize {
            let row = y * WIDTH as usize..(y + 1) * WIDTH as usize;
            output.data.extend_from_slice(&reference.data[row.clone()]);
            output.data.extend_from_slice(&own.data[row]);
        }
    }
    output.save(&dir.join("native-vs-preview.png"))?;
    if !comparable {
        return Err("原生控件与自绘结果存在可测差异，见对照图".into());
    }
    println!("PASS native bounds and RGB comparison (left native / right custom)");
    Ok(())
}
