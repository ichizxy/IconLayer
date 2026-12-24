//! Modal draft. Native edits, list boxes and combo boxes own tab order, IME
//! and accessible names. The preview receives only an immutable snapshot.
use super::{Design, checked, child, frame, send, theme};
mod surface;
use crate::{AppResult, shelf::collect::Plan};
use desktop_settings::collection::{Kind, MAX_RULES, Rule, Rules, Target};
use std::cell::{Cell, OnceCell, RefCell};
use surface::{Surface, template};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Controls::*, WindowsAndMessaging::*},
    },
    core::HSTRING,
};

const RULES: i32 = 10;
const ADD: i32 = 11;
const REMOVE: i32 = 12;
const UP: i32 = 13;
const DOWN: i32 = 14;
const ENABLED: i32 = 15;
const PAGE: i32 = 16;
const TYPE: i32 = 17;
const EXT: i32 = 18;
const WORD: i32 = 19;
const EXCLUDE: i32 = 20;
const SIZE: i32 = 21;
const DAYS: i32 = 22;
const AUTO: i32 = 23;
const RESET: i32 = 24;
const SKIPS: i32 = 25;
const PREVIEW: i32 = 26;
const COUNT: i32 = 27;
const APPLY: i32 = 28;
const SAVE: i32 = 1;
const CANCEL: i32 = 2;

pub(crate) struct Draft {
    pub rules: Rules,
    pub reset: bool,
    pub apply: Option<Plan>,
}

pub(crate) struct Snapshot<'a> {
    pub design: Design,
    pub pages: Vec<(Target, String)>,
    pub active: Target,
    pub exemptions: usize,
    pub names: &'a [crate::Item],
    pub preview: &'a dyn Fn(&Rules, bool) -> Plan,
}

struct Editor<'a> {
    view: Snapshot<'a>,
    surface: OnceCell<Surface>,
    rows: RefCell<Vec<Rule>>,
    automatic: bool,
    index: Cell<usize>,
    updating: Cell<bool>,
    answer: RefCell<Option<Draft>>,
}

fn set(h: HWND, id: i32, name: &str) {
    unsafe {
        let _ = SetWindowTextW(child(h, id), &HSTRING::from(name));
    }
}
fn get(h: HWND, id: i32) -> String {
    let mut buf = [0u16; 130];
    let n = unsafe { GetWindowTextW(child(h, id), &mut buf) };
    String::from_utf16_lossy(&buf[..n as usize])
        .trim()
        .to_owned()
}
fn check(h: HWND, id: i32, on: bool) {
    send(child(h, id), BM_SETCHECK, usize::from(on), 0);
}
fn enable(h: HWND, id: i32, on: bool) {
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(child(h, id), on);
    }
}
// Measure the actual list font. Short lists should never show a scrollbar.
fn fit_list(list: HWND, labels: &[String], padding: i32) {
    unsafe {
        let dc = GetDC(Some(list));
        if dc.is_invalid() {
            return;
        }
        let old = SelectObject(dc, HGDIOBJ(send(list, WM_GETFONT, 0, 0) as _));
        let mut width = 0;
        for text in labels {
            let mut size = windows::Win32::Foundation::SIZE::default();
            let label = text.encode_utf16().collect::<Vec<_>>();
            if GetTextExtentPoint32W(dc, &label, &mut size).as_bool() {
                width = width.max(size.cx + padding);
            }
        }
        SelectObject(dc, old);
        ReleaseDC(Some(list), dc);
        send(list, LB_SETHORIZONTALEXTENT, width as _, 0);
    }
}
fn add(h: HWND, id: i32, text: &str) {
    let item = child(h, id);
    let combo = matches!(id, PAGE | TYPE);
    send(
        item,
        if combo { CB_ADDSTRING } else { LB_ADDSTRING },
        0,
        HSTRING::from(text).as_ptr() as _,
    );
}

impl Editor<'_> {
    fn init(&self, h: HWND) {
        for (_, name) in &self.view.pages {
            add(h, PAGE, name);
        }
        for (_, kind) in Kind::ALL {
            add(h, TYPE, kind);
        }
        check(h, AUTO, self.automatic);
        if self.view.exemptions == 0 {
            unsafe {
                let _ = ShowWindow(child(h, RESET), SW_HIDE);
            }
        } else {
            set(
                h,
                RESET,
                &format!("解除全部手动豁免（{}）", self.view.exemptions),
            );
        }
        for id in [EXT, WORD, EXCLUDE, SIZE, DAYS] {
            send(child(h, id), EM_SETLIMITTEXT, 128, 0);
        }
        for (id, cue) in [
            (EXT, "png, jpg, webp"),
            (WORD, "例如：截图"),
            (EXCLUDE, "临时, 草稿"),
        ] {
            send(
                child(h, id),
                EM_SETCUEBANNER,
                0,
                HSTRING::from(cue).as_ptr() as _,
            );
        }
        self.select(h, self.index.get());
    }

    fn target(&self, t: Target) -> &str {
        self.view
            .pages
            .iter()
            .find(|(k, _)| *k == t)
            .map_or("目标失效", |(_, s)| s)
    }

    fn labels(&self, h: HWND) {
        let list = child(h, RULES);
        let top = send(list, LB_GETTOPINDEX, 0, 0);
        send(list, WM_SETREDRAW, 0, 0);
        send(list, LB_RESETCONTENT, 0, 0);
        let mut labels = Vec::new();
        for (i, r) in self.rows.borrow().iter().enumerate() {
            let mark = if !self.view.pages.iter().any(|(t, _)| *t == r.target) {
                "待修复 · "
            } else if r.enabled {
                ""
            } else {
                "停用 · "
            };
            labels.push(format!(
                "{}. {mark}{} → {}",
                i + 1,
                r.title(),
                self.target(r.target)
            ));
        }
        for name in &labels {
            add(h, RULES, name);
        }
        send(list, LB_SETTOPINDEX, top.max(0) as _, 0);
        send(list, LB_SETCURSEL, self.index.get(), 0);
        send(list, WM_SETREDRAW, 1, 0);
        super::invalidate(list);
    }

    fn select(&self, h: HWND, i: usize) {
        let rows = self.rows.borrow();
        let n = rows.len();
        self.index.set(i.min(n.saturating_sub(1)));
        self.labels(h);
        for id in [
            REMOVE, ENABLED, PAGE, TYPE, EXT, WORD, EXCLUDE, SIZE, DAYS, AUTO,
        ] {
            enable(h, id, n > 0);
        }
        enable(h, ADD, n < MAX_RULES);
        enable(h, UP, self.index.get() > 0);
        enable(h, DOWN, self.index.get() + 1 < n);
        if n == 0 {
            check(h, AUTO, false);
        }
        let r = rows.get(self.index.get());
        check(h, ENABLED, r.is_some_and(|r| r.enabled));
        let page = r.and_then(|r| self.view.pages.iter().position(|(t, _)| *t == r.target));
        send(child(h, PAGE), CB_SETCURSEL, page.unwrap_or(usize::MAX), 0);
        send(
            child(h, TYPE),
            CB_SETCURSEL,
            r.map_or(usize::MAX, |r| r.kind as usize),
            0,
        );
        for (id, s) in [
            (EXT, r.map(|v| &v.extensions)),
            (WORD, r.map(|v| &v.keyword)),
            (EXCLUDE, r.map(|v| &v.exclude)),
        ] {
            set(h, id, s.map_or("", String::as_str));
        }
        set(
            h,
            SIZE,
            &r.and_then(|v| v.min_kb)
                .map(|n| n.to_string())
                .unwrap_or_default(),
        );
        set(
            h,
            DAYS,
            &r.and_then(|v| v.days)
                .map(|n| n.to_string())
                .unwrap_or_default(),
        );
    }

    fn sync(&self, h: HWND) -> AppResult<()> {
        let mut rows = self.rows.borrow_mut();
        let Some(r) = rows.get_mut(self.index.get()) else {
            return Ok(());
        };
        if let Some((t, _)) = self
            .view
            .pages
            .get(send(child(h, PAGE), CB_GETCURSEL, 0, 0) as usize)
        {
            r.target = *t;
        }
        r.kind = Kind::ALL
            .get(send(child(h, TYPE), CB_GETCURSEL, 0, 0) as usize)
            .ok_or("请选择项目类型")?
            .0;
        r.enabled = checked(h, ENABLED);
        if r.kind != Kind::Folder {
            r.extensions = get(h, EXT);
            let kb = get(h, SIZE);
            r.min_kb = if kb.is_empty() {
                None
            } else {
                Some(kb.parse().map_err(|_| "大小超出范围")?)
            };
        }
        r.keyword = get(h, WORD);
        r.exclude = get(h, EXCLUDE);
        let days = get(h, DAYS);
        r.days = if days.is_empty() {
            None
        } else {
            Some(days.parse().map_err(|_| "天数超出范围")?)
        };
        Ok(())
    }

    fn update(&self, h: HWND, id: i32) -> AppResult<()> {
        let i = self.index.get();
        if id != REMOVE {
            if let Err(e) = self.sync(h) {
                send(child(h, RULES), LB_SETCURSEL, i, 0);
                return Err(e);
            }
        }
        match id {
            RULES => self.select(h, send(child(h, RULES), LB_GETCURSEL, 0, 0) as usize),
            ADD if self.rows.borrow().len() < MAX_RULES => {
                self.rows.borrow_mut().push(Rule::new(self.view.active));
                self.select(h, usize::MAX);
            }
            REMOVE if i < self.rows.borrow().len() => {
                self.rows.borrow_mut().remove(i);
                self.select(h, i);
            }
            UP | DOWN => {
                let next = if id == UP { i.saturating_sub(1) } else { i + 1 };
                if next < self.rows.borrow().len() {
                    self.rows.borrow_mut().swap(i, next);
                    self.select(h, next);
                }
            }
            _ => self.labels(h),
        }
        let files = self
            .rows
            .borrow()
            .get(self.index.get())
            .is_some_and(|r| r.kind != Kind::Folder);
        for field in [EXT, SIZE] {
            enable(h, field, files);
        }
        let mut rules = Rules {
            automatic: checked(h, AUTO),
            rows: self.rows.borrow().clone(),
        };
        // Keep unused file filters in the draft so a temporary change of
        // category can be reversed. Never apply or store them on a folder.
        for rule in &mut rules.rows {
            if rule.kind == Kind::Folder {
                rule.extensions.clear();
                rule.min_kb = None;
            }
        }
        rules.validate()?;
        let reset = checked(h, RESET);
        let plan = (self.view.preview)(&rules, reset);
        let n = plan.indices().count();
        let list = child(h, PREVIEW);
        send(list, WM_SETREDRAW, 0, 0);
        send(list, LB_RESETCONTENT, 0, 0);
        let mut labels = Vec::new();
        let mut headers = Vec::new();
        for group in &plan.groups {
            if let Some((_, name)) = self.view.pages.iter().find(|(t, _)| t.tab == group.tab) {
                headers.push(labels.len());
                labels.push(format!("{}  ·  {} 项", name, group.indices.len()));
            }
            for &i in &group.indices {
                labels.push(self.view.names[i].name.clone());
            }
        }
        let skipped = labels.len();
        if checked(h, SKIPS) {
            for &(i, why) in &plan.skipped {
                labels.push(format!("{why}    {}", self.view.names[i].name));
            }
        }
        for name in &labels {
            add(h, PREVIEW, name);
        }
        for index in headers {
            send(list, LB_SETITEMDATA, index, surface::GROUP);
        }
        for index in skipped..labels.len() {
            send(list, LB_SETITEMDATA, index, surface::SKIP);
        }
        let ui = self.surface.get().unwrap();
        fit_list(list, &labels, ui.px(46));
        ui.preview.replace(labels);
        send(list, WM_SETREDRAW, 1, 0);
        super::invalidate(list);
        let invalid = rules
            .rows
            .iter()
            .any(|r| r.enabled && !self.view.pages.iter().any(|(t, _)| *t == r.target));
        if invalid {
            return Err("目标失效，请重新选择标签页或停用规则".into());
        }
        let status = if n == 0 {
            format!("无匹配项  ·  跳过 {} 项", plan.skipped.len())
        } else {
            format!("将收纳 {n} 项  ·  跳过 {} 项", plan.skipped.len())
        };
        set(h, COUNT, &status);
        enable(h, SAVE, true);
        enable(h, APPLY, n > 0);
        if id == SAVE || id == APPLY && n > 0 {
            self.answer.replace(Some(Draft {
                rules,
                reset,
                apply: (id == APPLY).then_some(plan),
            }));
            unsafe {
                let _ = EndDialog(h, 1);
            }
        }
        Ok(())
    }
}

unsafe extern "system" fn procedure(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(h, GWLP_USERDATA, l.0);
        }
        let Some(e) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Editor).as_ref() else {
            return 0;
        };
        let id = (w.0 & 0xffff) as i32;
        let code = (w.0 >> 16) as u32;
        if msg == WM_CLOSE || msg == WM_COMMAND && matches!(id, CANCEL | frame::CLOSE) {
            let _ = EndDialog(h, 2);
            return 1;
        }
        if msg == WM_INITDIALOG {
            e.updating.set(true);
            if Surface::open(h, e).is_err() {
                let _ = EndDialog(h, -1);
                return 1;
            }
            e.updating.set(false);
        } else if let Some(ui) = e.surface.get()
            && let Some(result) = ui.message(h, e, msg, w, l)
        {
            return result;
        }
        if msg != WM_INITDIALOG
            && !(msg == WM_COMMAND
                && match id {
                    RULES => code == LBN_SELCHANGE,
                    PAGE | TYPE => code == CBN_SELCHANGE,
                    EXT | WORD | EXCLUDE | SIZE | DAYS => code == EN_CHANGE,
                    ENABLED | ADD | REMOVE | UP | DOWN | AUTO | SKIPS | RESET | SAVE | APPLY => {
                        code == BN_CLICKED
                    }
                    _ => false,
                })
        {
            return 0;
        }
        if e.updating.replace(true) {
            return 0;
        }
        if msg == WM_INITDIALOG {
            e.init(h);
        }
        let result = e.update(h, if msg == WM_INITDIALOG { 0 } else { id });
        e.surface.get().unwrap().invalid.set(result.is_err());
        if let Err(reason) = result {
            set(h, COUNT, &reason);
            send(child(h, PREVIEW), LB_RESETCONTENT, 0, 0);
            enable(h, SAVE, false);
            enable(h, APPLY, false);
        }
        super::invalidate(child(h, COUNT));
        super::invalidate(h);
        e.updating.set(false);
        1
    }
}

pub(crate) fn edit(owner: HWND, view: Snapshot<'_>, mut rules: Rules) -> AppResult<Option<Draft>> {
    if rules.rows.is_empty() {
        rules.rows.push(Rule::new(view.active));
    }
    let index = rules
        .rows
        .iter()
        .position(|r| r.target == view.active)
        .unwrap_or_default();
    let editor = Editor {
        view,
        surface: OnceCell::new(),
        rows: RefCell::new(rules.rows),
        automatic: rules.automatic,
        index: Cell::new(index),
        updating: Cell::new(false),
        answer: RefCell::new(None),
    };
    let ui = template();
    let result = unsafe {
        DialogBoxIndirectParamW(
            None,
            ui.as_ptr().cast(),
            Some(owner),
            Some(procedure),
            LPARAM((&raw const editor) as isize),
        )
    };
    match result {
        1 => Ok(editor.answer.into_inner()),
        2 => Ok(None),
        _ => Err("无法打开自动收纳窗口".into()),
    }
}

#[test]
fn rule_dialog_reorders_validates_and_accepts_on_private_desktop() -> AppResult<()> {
    crate::settings::private_session(|owner| {
        let dir = crate::fixture::fresh_dir("rule-dialog")?;
        for (design, file) in [(Design::Day, "rules.png"), (Design::Night, "night.png")] {
            let active = Target {
                panel: 1,
                tab: 2,
                binding: 77,
            };
            let other = Target {
                panel: 3,
                tab: 4,
                binding: 88,
            };
            let names = ["截图-01.png", "海岸.jpg", "笔记.txt"].map(|name| crate::Item {
                name: name.into(),
                source: name.into(),
            });
            let preview = |_: &Rules, _: bool| Plan {
                groups: vec![crate::shelf::collect::Group {
                    tab: 2,
                    indices: vec![0, 1],
                }],
                skipped: vec![(2, "未匹配")],
            };
            let view = Snapshot {
                design,
                pages: vec![(active, "图片".into()), (other, "文档".into())],
                active,
                exemptions: 2,
                names: &names,
                preview: &preview,
            };
            let mut second = Rule::new(other);
            second.kind = Kind::Document;
            let editor = Editor {
                view,
                surface: OnceCell::new(),
                rows: RefCell::new(vec![Rule::new(active), second]),
                automatic: false,
                index: Cell::new(0),
                updating: Cell::new(false),
                answer: RefCell::new(None),
            };
            let ui = template();
            let h = unsafe {
                CreateDialogIndirectParamW(
                    None,
                    ui.as_ptr().cast(),
                    Some(owner),
                    Some(procedure),
                    LPARAM((&raw const editor) as isize),
                )
            }
            .map_err(crate::shell::error)?;
            unsafe {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
            let click = |id| send(child(h, id), BM_CLICK, 0, 0);
            assert_eq!(send(child(h, PREVIEW), LB_GETCOUNT, 0, 0), 3);
            click(SKIPS);
            assert_eq!(send(child(h, PREVIEW), LB_GETCOUNT, 0, 0), 4);
            click(AUTO);
            assert!(checked(h, AUTO));
            set(h, EXT, "jpg, png");
            click(DOWN);
            assert_eq!(editor.rows.borrow()[1].extensions, "jpg, png");
            assert_eq!(editor.rows.borrow()[0].target, other);
            click(UP);
            click(ADD);
            assert_eq!(editor.rows.borrow().len(), 3);
            click(REMOVE);
            send(child(h, RULES), LB_SETCURSEL, 0, 0);
            send(
                h,
                WM_COMMAND,
                RULES as usize | ((LBN_SELCHANGE as usize) << 16),
                0,
            );
            assert_eq!(get(h, EXT), "jpg, png");
            let mut rect = RECT::default();
            unsafe { GetWindowRect(h, &mut rect) }.map_err(crate::shell::error)?;
            let mut dib = crate::pixels::Dib::new(rect.right - rect.left, rect.bottom - rect.top)?;
            send(
                h,
                WM_PRINT,
                dib.dc.0 as _,
                (PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN | PRF_NONCLIENT) as _,
            );
            dib.image().save(&dir.join(file))?;
            let ui = editor.surface.get().unwrap();
            let palette =
                theme::Palette::styled(design, theme::system_dark(), theme::high_contrast());
            let pixel = |x, y| unsafe { GetPixel(dib.dc, ui.px(x), ui.px(y)) };
            assert_eq!(pixel(6, 120), theme::rgb(palette.soft));
            assert_eq!(pixel(300, 20), theme::rgb(palette.paper));
            let change_type = |kind: Kind| {
                send(child(h, TYPE), CB_SETCURSEL, kind as usize, 0);
                send(
                    h,
                    WM_COMMAND,
                    TYPE as usize | ((CBN_SELCHANGE as usize) << 16),
                    0,
                );
            };
            change_type(Kind::Folder);
            assert!(
                !unsafe {
                    windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(child(h, EXT))
                }
                .as_bool()
            );
            change_type(Kind::Image);
            assert_eq!(get(h, EXT), "jpg, png");
            set(h, EXT, "*.??");
            assert!(
                !unsafe {
                    windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(child(h, APPLY))
                }
                .as_bool()
            );
            assert!(editor.answer.borrow().is_none());
            set(h, EXT, ".png, .jpg");
            click(APPLY);
            let answer = editor.answer.take().unwrap();
            assert_eq!(answer.apply.unwrap().indices().count(), 2);
            assert!(answer.rules.automatic);
            assert_eq!(answer.rules.rows[0].extensions, ".png, .jpg");
            if unsafe { IsWindow(Some(h)) }.as_bool() {
                unsafe { DestroyWindow(h) }.map_err(crate::shell::error)?;
            }
        }
        Ok(())
    })
}
