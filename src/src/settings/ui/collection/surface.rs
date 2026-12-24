//! Use the same frame, typography, control states and colors as the settings
//! window. The dialog manager still owns focus traversal and default actions.
use super::*;
use crate::{
    settings::theme::{Button, Canvas, Palette, rect, rgb},
    shell::error,
    text::Font,
};
use windows::{
    Win32::{
        System::SystemServices::SS_CENTERIMAGE,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*},
    },
    core::{PCWSTR, w},
};

const WIDTH: i32 = 824;
const HEIGHT: i32 = 610;
const RAIL: i32 = 248;
const FOOT: i32 = 542;
const LEFT: i32 = RAIL + 24;
const RIGHT: i32 = WIDTH - 24;
const PRIORITY: i32 = 40;
const LABEL: i32 = 100;
const ROW: i32 = 60;
const LINE: i32 = 29;
pub(super) const GROUP: isize = 1;
pub(super) const SKIP: isize = 2;

// One declaration drives creation, tab order, DPI changes and field borders.
// Coordinates are DIPs. Never encode them as font-dependent dialog units.
fn layout(mut item: impl FnMut(u16, i32, RECT, u32, &str)) {
    let tab = WS_TABSTOP.0;
    let list = (WS_TABSTOP | WS_VSCROLL).0
        | (LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32;
    let check = tab | BS_AUTOCHECKBOX as u32;
    let dropdown = tab | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32;
    let edit = tab | ES_AUTOHSCROLL as u32;
    let label = SS_CENTERIMAGE.0;
    item(0x80, AUTO, rect(560, 8, 752, 42), check, "自动收纳新增项目");
    item(0x82, PRIORITY, rect(22, 66, 146, 100), label, "规则优先级");
    item(0x80, ADD, rect(156, 67, 228, 99), tab, "新增");
    item(
        0x83,
        RULES,
        rect(12, 110, 236, 470),
        list | LBS_NOTIFY as u32,
        "",
    );
    for (n, (id, text)) in [(UP, "上移"), (DOWN, "下移"), (REMOVE, "删除")]
        .into_iter()
        .enumerate()
    {
        let x = 20 + n as i32 * 72;
        item(0x80, id, rect(x, 488, x + 64, 522), tab, text);
    }
    item(
        0x82,
        LABEL + PAGE,
        rect(LEFT, 66, LEFT + 62, 100),
        label,
        "收纳到",
    );
    item(0x85, PAGE, rect(LEFT + 62, 66, 622, 100), dropdown, "");
    item(
        0x80,
        ENABLED,
        rect(650, 66, RIGHT + 8, 100),
        check,
        "启用此规则",
    );
    for (n, (id, text)) in [
        (TYPE, "项目类型"),
        (EXT, "扩展名"),
        (WORD, "名称包含"),
        (EXCLUDE, "名称排除"),
        (SIZE, "最小文件大小（KB）"),
        (DAYS, "最近修改（天内）"),
    ]
    .into_iter()
    .enumerate()
    {
        let x = LEFT + n as i32 % 2 * 274;
        let y = 115 + n as i32 / 2 * 70;
        item(0x82, LABEL + id, rect(x, y, x + 254, y + 22), label, text);
        let flags = match id {
            TYPE => dropdown,
            SIZE | DAYS => edit | ES_NUMBER as u32,
            _ => edit,
        };
        item(
            if id == TYPE { 0x85 } else { 0x81 },
            id,
            rect(x, y + 26, x + 254, y + 60),
            flags,
            "",
        );
    }
    item(0x82, COUNT, rect(LEFT, 340, 626, 372), label, "收纳预览");
    item(
        0x80,
        SKIPS,
        rect(640, 340, RIGHT + 8, 372),
        check,
        "显示跳过原因",
    );
    item(
        0x83,
        PREVIEW,
        rect(LEFT, 378, RIGHT, 523),
        list | WS_HSCROLL.0,
        "",
    );
    item(0x80, RESET, rect(14, 558, 260, 594), check, "解除手动豁免");
    item(0x80, APPLY, rect(486, 558, 606, 594), tab, "保存并整理");
    item(
        0x80,
        SAVE,
        rect(616, 558, 704, 594),
        tab | BS_DEFPUSHBUTTON as u32,
        "只保存",
    );
    item(0x80, CANCEL, rect(714, 558, RIGHT, 594), tab, "取消");
}

pub(super) fn template() -> Vec<u32> {
    let style = frame::STYLE.0;
    let mut v: Vec<u16> = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        0,
        0,
        0,
        1,
        1,
        0,
        0,
    ];
    v.extend("自动收纳".encode_utf16().chain([0]));
    layout(|class, id, _, flags, label| {
        if v.len() % 2 != 0 {
            v.push(0);
        }
        v[4] += 1;
        let style = (WS_CHILD | WS_VISIBLE).0 | flags;
        v.extend([
            style as u16,
            (style >> 16) as u16,
            0,
            0,
            0,
            0,
            1,
            1,
            id as u16,
            0xffff,
            class,
        ]);
        v.extend(label.encode_utf16().chain([0, 0]));
    });
    v.chunks(2)
        .map(|a| u32::from(a[0]) | u32::from(*a.get(1).unwrap_or(&0)) << 16)
        .collect()
}

struct Look {
    dpi: i32,
    body: Font,
    heading: Font,
    title: Font,
    icon: Font,
    arrow: Font,
}
impl Look {
    fn new(design: Design, dpi: i32) -> AppResult<Self> {
        let typeface = design.definition().typography;
        let family = HSTRING::from(typeface.family);
        let font =
            |height, weight| theme::font((height * dpi + 48) / 96, weight, PCWSTR(family.as_ptr()));
        Ok(Self {
            dpi,
            body: font(typeface.body, 400)?,
            heading: font(typeface.heading, 600)?,
            title: font(typeface.title, 600)?,
            icon: theme::font((16 * dpi + 48) / 96, 400, w!("Segoe MDL2 Assets"))?,
            arrow: theme::font((11 * dpi + 48) / 96, 400, w!("Segoe MDL2 Assets"))?,
        })
    }
}

pub(super) struct Surface {
    look: RefCell<Look>,
    pub(super) preview: RefCell<Vec<String>>,
    palette: Cell<Palette>,
    buffer: theme::Buffer,
    motion: theme::Controls,
    pub(super) invalid: Cell<bool>,
}

fn position(suggested: Option<(u32, RECT)>) -> AppResult<(i32, RECT)> {
    let (dpi, work) = super::super::Placement::work_area(suggested)?;
    let (w, h) = (work.right - work.left, work.bottom - work.top);
    let dpi = (dpi as i32).min(w * 96 / WIDTH).min(h * 96 / HEIGHT).max(1);
    let (width, height) = ((WIDTH * dpi + 48) / 96, (HEIGHT * dpi + 48) / 96);
    let (x, y) = suggested
        .map(|(_, r)| (r.left, r.top))
        .unwrap_or((work.left + (w - width) / 2, work.top + (h - height) / 2));
    let x = x.clamp(work.left, (work.right - width).max(work.left));
    let y = y.clamp(work.top, (work.bottom - height).max(work.top));
    Ok((dpi, rect(x, y, x + width, y + height)))
}

impl Surface {
    pub(super) fn open(h: HWND, e: &Editor) -> AppResult<()> {
        let design = e.view.design;
        let (dpi, area) = position(None)?;
        let palette = Palette::styled(design, theme::system_dark(), theme::high_contrast());
        let motion = theme::Controls::new(h, palette.contrast);
        motion.set_design(design);
        let ui = Self {
            look: RefCell::new(Look::new(design, dpi)?),
            preview: RefCell::default(),
            palette: Cell::new(palette),
            buffer: Default::default(),
            motion,
            invalid: Cell::new(false),
        };
        e.surface.set(ui).map_err(|_| "重复初始化自动收纳窗口")?;
        unsafe {
            let _ = SetDialogDpiChangeBehavior(h, DDC_DISABLE_ALL, DDC_DISABLE_ALL);
        }
        for id in [TYPE, PAGE] {
            theme::style_combo(child(h, id));
        }
        let ui = e.surface.get().unwrap();
        ui.hints(h);
        ui.arrange(h, area)
    }

    fn hints(&self, h: HWND) {
        for id in [EXT, WORD, EXCLUDE] {
            super::super::paint::edit_hint(child(h, id), self.palette.get());
        }
    }

    pub(super) fn px(&self, n: i32) -> i32 {
        (self.look.borrow().dpi * n + 48) / 96
    }
    fn scale(&self, r: RECT) -> RECT {
        rect(
            self.px(r.left),
            self.px(r.top),
            self.px(r.right),
            self.px(r.bottom),
        )
    }

    fn arrange(&self, h: HWND, area: RECT) -> AppResult<()> {
        let pos = |handle, r: RECT| unsafe {
            SetWindowPos(
                handle,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .map_err(error)
        };
        pos(h, area)?;
        let look = self.look.borrow();
        frame::arrange(h, look.dpi)?;
        let mut result = Ok(());
        layout(|_, id, r, _, _| {
            let ctrl = child(h, id);
            let font = if matches!(id, PRIORITY | COUNT) {
                &look.heading
            } else {
                &look.body
            };
            send(ctrl, WM_SETFONT, font.0.0 as _, 0);
            let mut r = self.scale(r);
            let height = r.bottom - r.top;
            match id {
                RULES | PREVIEW => {
                    send(
                        ctrl,
                        LB_SETITEMHEIGHT,
                        0,
                        self.px(if id == RULES { ROW } else { LINE }) as _,
                    );
                }
                TYPE | PAGE => {
                    r.bottom = r.top + self.px(290);
                }
                EXT..=DAYS => {
                    r.left += self.px(10);
                    r.right -= self.px(10);
                    r.top += self.px(6);
                    r.bottom -= self.px(4);
                }
                _ => {}
            }
            if result.is_ok() {
                result = pos(ctrl, r);
                if matches!(id, PAGE | TYPE) {
                    // A native combo restores the default face height on WM_SIZE.
                    send(ctrl, CB_SETITEMHEIGHT, usize::MAX, (height - 6).max(1) as _);
                }
            }
        });
        super::super::invalidate(h);
        result
    }

    fn paint(&self, dc: HDC, r: RECT, draw: impl FnOnce(&mut Canvas)) -> bool {
        self.buffer
            .paint(dc, r, |image| {
                let mut c = Canvas {
                    image,
                    dpi: self.look.borrow().dpi,
                    colors: self.palette.get(),
                };
                draw(&mut c);
            })
            .is_ok()
    }

    fn background(&self, h: HWND, dc: HDC) {
        let mut bounds = RECT::default();
        if unsafe { GetClientRect(h, &mut bounds) }.is_err() {
            return;
        }
        let a = self.palette.get();
        self.paint(dc, bounds, |c| {
            c.fill(bounds, a.paper, 0);
            let rail = self.scale(rect(0, frame::HEADER, RAIL, FOOT));
            c.fill(rail, a.soft, 0);
            c.fill(
                rect(rail.right - 1, rail.top, rail.right, rail.bottom),
                a.line,
                0,
            );
            for (start, y, end) in [
                (0, frame::HEADER, WIDTH),
                (LEFT, 330, RIGHT),
                (0, FOOT, WIDTH),
            ] {
                c.fill(
                    rect(self.px(start), self.px(y), self.px(end), self.px(y) + 1),
                    a.line,
                    0,
                );
            }
            c.text(
                self.scale(rect(22, 0, 400, frame::HEADER)),
                "自动收纳",
                &self.look.borrow().title,
                a.ink,
                DT_LEFT,
            );
            layout(|_, id, r, _, _| {
                if matches!(id, EXT..=DAYS) {
                    let ctrl = child(h, id);
                    let focused = unsafe { GetFocus() } == ctrl;
                    let enabled = unsafe { IsWindowEnabled(ctrl) }.as_bool();
                    c.field(self.scale(r), enabled, focused, false);
                }
            });
        });
    }

    fn button(&self, h: HWND, d: &NMCUSTOMDRAW) -> bool {
        let id = d.hdr.idFrom as i32;
        let look = self.look.borrow();
        let a = self.palette.get();
        if id == frame::CLOSE {
            return frame::paint(d, &self.buffer, &self.motion, look.dpi, a);
        }
        if a.contrast {
            return false;
        }
        let on = checked(h, id);
        let state = self.motion.button(d, on);
        let kind = match id {
            AUTO | ENABLED | SKIPS | RESET => {
                Button::Switch(self.motion.toggle(id, on, state.enabled))
            }
            SAVE => Button::Primary,
            _ => Button::Secondary,
        };
        let label = get(h, id);
        self.paint(d.hdc, d.rc, |c| {
            let rail = matches!(id, ADD | UP | DOWN | REMOVE);
            c.fill(d.rc, if rail { a.soft } else { a.paper }, 0);
            c.button(d.rc, state, kind, &label, &look.body, &look.icon);
            if state.focused {
                c.focus(d.rc, id == SAVE);
            }
        })
    }

    fn row(&self, e: &Editor, d: &DRAWITEMSTRUCT) -> bool {
        let rule = d.CtlID == RULES as u32;
        let i = d.itemID as usize;
        let selected = d.itemState.0 & ODS_SELECTED.0 != 0;
        let a = self.palette.get();
        let look = self.look.borrow();
        let px = |v| self.px(v);
        let r = rect(
            0,
            0,
            d.rcItem.right - d.rcItem.left,
            d.rcItem.bottom - d.rcItem.top,
        );
        let inverse = selected && a.contrast;
        let ink = if inverse { a.on_blue } else { a.ink };
        let muted = if inverse { a.on_blue } else { a.muted };
        let accent = if inverse { a.on_blue } else { a.accent };
        self.paint(d.hDC, d.rcItem, |c| {
            let bg = if rule { a.soft } else { a.paper };
            c.fill(r, bg, 0);
            if selected {
                let face = if inverse {
                    a.blue
                } else {
                    theme::mix(a.paper, a.accent, 36)
                };
                c.fill(rect(0, px(1), r.right, r.bottom - px(1)), face, px(8));
                if rule {
                    c.fill(rect(0, px(14), px(3), r.bottom - px(14)), accent, px(2));
                }
            }
            if rule {
                if let Ok(rows) = e.rows.try_borrow()
                    && let Some(row) = rows.get(i)
                {
                    let missing = !e.view.pages.iter().any(|(t, _)| *t == row.target);
                    let target = if row.enabled {
                        e.target(row.target).to_owned()
                    } else {
                        format!("停用 · {}", e.target(row.target))
                    };
                    let color = if selected { accent } else { muted };
                    c.text(
                        rect(px(5), 0, px(38), r.bottom),
                        &(i + 1).to_string(),
                        &look.body,
                        color,
                        DT_CENTER,
                    );
                    c.text(
                        rect(px(41), px(7), r.right - px(10), px(30)),
                        &row.title(),
                        &look.heading,
                        if row.enabled { ink } else { muted },
                        DT_LEFT,
                    );
                    c.text(
                        rect(px(41), px(29), px(60), px(53)),
                        "\u{e72a}",
                        &look.arrow,
                        color,
                        DT_LEFT,
                    );
                    c.text(
                        rect(px(60), px(29), r.right - px(10), px(53)),
                        &target,
                        &look.body,
                        if missing && !inverse { a.error } else { color },
                        DT_LEFT,
                    );
                }
            } else if let Some(text) = self.preview.borrow().get(i) {
                let (icon, font, color, x) = match d.itemData as isize {
                    GROUP => ("\u{e7b8}", &look.heading, ink, 27),
                    SKIP => ("\u{e738}", &look.body, muted, 27),
                    _ => ("\u{e8a5}", &look.body, ink, 39),
                };
                c.text(
                    rect(px(x - 26), 0, px(x - 4), r.bottom),
                    icon,
                    &look.icon,
                    if d.itemData as isize == GROUP {
                        accent
                    } else {
                        muted
                    },
                    DT_CENTER,
                );
                c.text(
                    rect(px(x), 0, r.right - px(6), r.bottom),
                    text,
                    font,
                    color,
                    DT_LEFT,
                );
            }
            if d.itemState.0 & ODS_FOCUS.0 != 0 && d.itemState.0 & ODS_NOFOCUSRECT.0 == 0 {
                c.focus(r, inverse);
            }
        })
    }

    // Unlike a WNDPROC, a DLGPROC returns most message values via DWLP_MSGRESULT.
    pub(super) unsafe fn message(
        &self,
        h: HWND,
        e: &Editor,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> Option<isize> {
        if self.motion.message(msg, w) {
            return Some(1);
        }
        let a = self.palette.get();
        unsafe {
            let value = match msg {
                WM_NCHITTEST => frame::hit(h, l, self.look.borrow().dpi).0,
                WM_DPICHANGED if l.0 != 0 => {
                    if let Ok((dpi, area)) =
                        position(Some(((w.0 & 0xffff) as _, *(l.0 as *const RECT))))
                        && let Ok(look) = Look::new(e.view.design, dpi)
                    {
                        let _old = self.look.replace(look);
                        let _ = self.arrange(h, area);
                        fit_list(child(h, PREVIEW), &self.preview.borrow(), self.px(46));
                    }
                    0
                }
                WM_THEMECHANGED | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
                    theme::refresh_system_theme();
                    let next = Palette::styled(
                        e.view.design,
                        theme::system_dark(),
                        theme::high_contrast(),
                    );
                    self.palette.set(next);
                    self.hints(h);
                    self.motion.preferences(next.contrast);
                    let _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
                    return None;
                }
                WM_COMMAND
                    if matches!((w.0 & 0xffff) as i32, EXT..=DAYS)
                        && matches!((w.0 >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) =>
                {
                    super::super::invalidate(h);
                    return None;
                }
                WM_NOTIFY if l.0 != 0 && (*(l.0 as *const NMHDR)).code == NM_CUSTOMDRAW => {
                    let d = &*(l.0 as *const NMCUSTOMDRAW);
                    if d.dwDrawStage != CDDS_PREPAINT || !self.button(h, d) {
                        return None;
                    }
                    CDRF_SKIPDEFAULT as isize
                }
                WM_DRAWITEM if matches!(w.0 as i32, PREVIEW | RULES) && l.0 != 0 => {
                    self.row(e, &*(l.0 as *const DRAWITEMSTRUCT)) as isize
                }
                theme::COMBO | theme::COMBO_HOT
                    if [PAGE, TYPE]
                        .into_iter()
                        .any(|id| child(h, id) == HWND(w.0 as _)) =>
                {
                    let look = self.look.borrow();
                    theme::Combo {
                        buffer: &self.buffer,
                        dpi: look.dpi,
                        palette: a,
                        body: &look.body,
                        icon: &look.arrow,
                        backdrop: a.paper,
                    }
                    .paint(
                        HWND(w.0 as _),
                        HDC(l.0 as _),
                        msg == theme::COMBO_HOT,
                    ) as isize
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                    let ctrl = HWND(l.0 as _);
                    let dc = HDC(w.0 as _);
                    let id = GetDlgCtrlID(ctrl);
                    let paper = if matches!(id, PRIORITY | RULES) {
                        a.soft
                    } else {
                        a.paper
                    };
                    let ink = if !IsWindowEnabled(ctrl).as_bool() {
                        a.disabled
                    } else if id == COUNT && self.invalid.get() {
                        a.error
                    } else {
                        a.ink
                    };
                    SetBkColor(dc, rgb(paper));
                    SetDCBrushColor(dc, rgb(paper));
                    SetTextColor(dc, rgb(ink));
                    return Some(GetStockObject(DC_BRUSH).0 as isize);
                }
                WM_ERASEBKGND => 1,
                WM_PAINT | WM_PRINTCLIENT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = if msg == WM_PAINT {
                        BeginPaint(h, &mut ps)
                    } else {
                        HDC(w.0 as _)
                    };
                    self.background(h, dc);
                    if msg == WM_PAINT {
                        let _ = EndPaint(h, &ps);
                    }
                    0
                }
                _ => return None,
            };
            SetWindowLongPtrW(h, WINDOW_LONG_PTR_INDEX(DWLP_MSGRESULT as i32), value);
            Some(1)
        }
    }
}
