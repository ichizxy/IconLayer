use super::*;
use crate::{
    application::rule_editor::{MATCH_FIELDS, RuleFields, describe},
    domain::organizer::{GroupId, Matcher, Rule},
};
use window::Window;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

const LIST: usize = 10;
const KIND: usize = 11;
const ADD: usize = 20;
const REMOVE: usize = 21;
const UP: usize = 22;
const DOWN: usize = 23;

#[derive(Clone, Copy, Default)]
struct Controls {
    list: HWND,
    kind: HWND,
    value: HWND,
    target: HWND,
    priority: HWND,
    status: HWND,
}
struct Editor {
    rules: RefCell<Vec<Rule>>,
    targets: Vec<(GroupId, String)>,
    selected: Cell<Option<usize>>,
    controls: Cell<Controls>,
    updating: Cell<bool>,
    done: Cell<bool>,
    accepted: Cell<bool>,
}
impl Editor {
    fn status(&self, text: &str) {
        unsafe {
            SetWindowTextW(self.controls.get().status, wide(text).as_ptr());
        }
    }
    fn commit(&self) -> Result<(), String> {
        let Some(index) = self.selected.get() else {
            return Ok(());
        };
        let controls = self.controls.get();
        let (kind, target) = unsafe {
            (
                SendMessageW(controls.kind, CB_GETCURSEL, 0, 0),
                SendMessageW(controls.target, CB_GETCURSEL, 0, 0),
            )
        };
        let kind = *MATCH_FIELDS.get(kind as usize).ok_or("请选择匹配方式")?;
        let target = self
            .targets
            .get(target as usize)
            .ok_or("请选择目标分类盒子")?
            .0;
        let fields = RuleFields {
            kind,
            target,
            text: window::text(controls.value),
            priority: window::text(controls.priority),
        };
        let rule = fields.parse(&self.targets.iter().map(|t| t.0).collect::<Vec<_>>())?;
        self.rules.borrow_mut()[index] = rule;
        self.status("");
        Ok(())
    }
    fn load(&self) {
        self.updating.set(true);
        let controls = self.controls.get();
        let rule = self
            .selected
            .get()
            .and_then(|i| self.rules.borrow().get(i).cloned());
        unsafe {
            for control in [
                controls.kind,
                controls.value,
                controls.target,
                controls.priority,
            ] {
                EnableWindow(control, rule.is_some() as i32);
            }
            if let Some(rule) = rule {
                let fields = RuleFields::from(&rule);
                let index = MATCH_FIELDS
                    .iter()
                    .position(|k| *k == fields.kind)
                    .unwrap_or(0);
                SendMessageW(controls.kind, CB_SETCURSEL, index, 0);
                SendMessageW(
                    controls.target,
                    CB_SETCURSEL,
                    self.targets
                        .iter()
                        .position(|t| t.0 == fields.target)
                        .unwrap_or(0),
                    0,
                );
                SetWindowTextW(controls.value, wide(&fields.text).as_ptr());
                SetWindowTextW(controls.priority, wide(&fields.priority).as_ptr());
                EnableWindow(controls.value, fields.kind.needs_text() as i32);
            } else {
                SetWindowTextW(controls.value, wide("").as_ptr());
                SetWindowTextW(controls.priority, wide("").as_ptr());
            }
        }
        self.updating.set(false);
    }
    fn refresh(&self) {
        self.updating.set(true);
        let list = self.controls.get().list;
        unsafe {
            SendMessageW(list, WM_SETREDRAW, 0, 0);
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            for rule in self.rules.borrow().iter() {
                let target = self
                    .targets
                    .iter()
                    .find(|t| t.0 == rule.target)
                    .map(|t| t.1.as_str())
                    .unwrap_or("目标已失效");
                SendMessageW(
                    list,
                    LB_ADDSTRING,
                    0,
                    wide(&describe(rule, target)).as_ptr() as isize,
                );
            }
            SendMessageW(
                list,
                LB_SETCURSEL,
                self.selected.get().unwrap_or(usize::MAX),
                0,
            );
            SendMessageW(list, WM_SETREDRAW, 1, 0);
            InvalidateRect(list, null(), 1);
        }
        self.updating.set(false);
        self.load();
    }
    fn command(&self, id: usize, notification: u16) {
        if self.updating.get() {
            return;
        }
        if id == IDCANCEL as usize {
            self.done.set(true);
            return;
        }
        if id == KIND && notification == CBN_SELCHANGE as u16 {
            let c = self.controls.get();
            let index = unsafe { SendMessageW(c.kind, CB_GETCURSEL, 0, 0) } as usize;
            unsafe {
                EnableWindow(
                    c.value,
                    MATCH_FIELDS.get(index).is_some_and(|k| k.needs_text()) as i32,
                );
            }
            return;
        }
        if id == LIST && notification != LBN_SELCHANGE as u16 {
            return;
        }
        if !matches!(id, LIST | ADD | REMOVE | UP | DOWN) && id != IDOK as usize {
            return;
        }
        if id != REMOVE {
            if let Err(error) = self.commit() {
                self.status(&error);
                if id == LIST {
                    unsafe {
                        SendMessageW(
                            self.controls.get().list,
                            LB_SETCURSEL,
                            self.selected.get().unwrap_or(usize::MAX),
                            0,
                        );
                    }
                }
                return;
            }
        }
        if id == IDOK as usize {
            self.accepted.set(true);
            self.done.set(true);
            return;
        }
        match id {
            LIST => {
                let index = unsafe { SendMessageW(self.controls.get().list, LB_GETCURSEL, 0, 0) };
                self.selected.set((index >= 0).then_some(index as usize));
            }
            ADD => {
                let mut rules = self.rules.borrow_mut();
                rules.push(Rule {
                    priority: 0,
                    target: self.targets[0].0,
                    matcher: Matcher::Extensions(vec!["txt".into()]),
                });
                self.selected.set(Some(rules.len() - 1));
            }
            REMOVE => {
                if let Some(index) = self.selected.get() {
                    let mut rules = self.rules.borrow_mut();
                    rules.remove(index);
                    self.selected.set(
                        (!rules.is_empty()).then_some(index.min(rules.len().saturating_sub(1))),
                    );
                    self.status("");
                }
            }
            UP | DOWN => {
                if let Some(index) = self.selected.get() {
                    let mut rules = self.rules.borrow_mut();
                    let next = if id == UP {
                        index.saturating_sub(1)
                    } else {
                        (index + 1).min(rules.len() - 1)
                    };
                    rules.swap(index, next);
                    self.selected.set(Some(next));
                }
            }
            _ => {}
        }
        self.refresh();
    }
}

pub(in crate::platform::windows) fn edit_rules(
    rules: Vec<Rule>,
    targets: Vec<(GroupId, String)>,
) -> AppResult<Option<Vec<Rule>>> {
    edit(rules, targets, false)
}
pub(super) fn probe(rules: Vec<Rule>, targets: Vec<(GroupId, String)>) -> AppResult<()> {
    edit(rules, targets, true).map(|_| ())
}
fn edit(
    rules: Vec<Rule>,
    targets: Vec<(GroupId, String)>,
    check: bool,
) -> AppResult<Option<Vec<Rule>>> {
    if targets.is_empty() {
        return Err("请先创建分类盒子".into());
    }
    let state = Editor {
        selected: Cell::new((!rules.is_empty()).then_some(0)),
        rules: RefCell::new(rules),
        targets,
        controls: Cell::new(Controls::default()),
        updating: Cell::new(false),
        done: Cell::new(false),
        accepted: Cell::new(false),
    };
    {
        let window = Window::new(
            &state,
            "DesktopOrganizer.RuleEditor.v1",
            "分类规则",
            740,
            500,
            Some(procedure),
        )?;
        window.control(
            "STATIC",
            "优先级大的先匹配；相同优先级按列表顺序。手动归属始终优先。",
            0,
            0,
            [18, 12, 690, 24],
        )?;
        let list = window.control(
            "LISTBOX",
            "",
            WS_BORDER | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32,
            LIST,
            [18, 44, 690, 210],
        )?;
        for (id, label, x) in [
            (ADD, "新增", 18),
            (REMOVE, "移除", 112),
            (UP, "上移", 206),
            (DOWN, "下移", 300),
        ] {
            window.control("BUTTON", label, WS_TABSTOP, id, [x, 266, 82, 28])?;
        }
        window.control("STATIC", "匹配方式", 0, 0, [18, 310, 110, 22])?;
        window.control(
            "STATIC",
            "匹配内容（扩展名以空格或逗号分隔）",
            0,
            0,
            [190, 310, 490, 22],
        )?;
        let kind = window.control(
            "COMBOBOX",
            "",
            WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
            KIND,
            [18, 334, 150, 180],
        )?;
        let value = window.control(
            "EDIT",
            "",
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            12,
            [190, 334, 518, 28],
        )?;
        window.control("STATIC", "目标盒子", 0, 0, [18, 374, 150, 22])?;
        let target = window.control(
            "COMBOBOX",
            "",
            WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
            13,
            [18, 398, 420, 180],
        )?;
        window.control("STATIC", "优先级（整数）", 0, 0, [460, 374, 240, 22])?;
        let priority = window.control(
            "EDIT",
            "0",
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            14,
            [460, 398, 248, 28],
        )?;
        let status = window.control("STATIC", "", 0, 15, [18, 438, 485, 42])?;
        window.control(
            "BUTTON",
            "保存",
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            IDOK as usize,
            [528, 447, 82, 30],
        )?;
        window.control(
            "BUTTON",
            "取消",
            WS_TABSTOP,
            IDCANCEL as usize,
            [626, 447, 82, 30],
        )?;
        state.controls.set(Controls {
            list,
            kind,
            value,
            target,
            priority,
            status,
        });
        unsafe {
            SendMessageW(value, EM_SETLIMITTEXT, 4096, 0);
            SendMessageW(priority, EM_SETLIMITTEXT, 16, 0);
            for kind_value in MATCH_FIELDS {
                SendMessageW(
                    kind,
                    CB_ADDSTRING,
                    0,
                    wide(kind_value.label()).as_ptr() as isize,
                );
            }
            for (id, name) in &state.targets {
                SendMessageW(
                    target,
                    CB_ADDSTRING,
                    0,
                    wide(&format!("{name}（{id}）")).as_ptr() as isize,
                );
            }
        }
        state.refresh();
        if check {
            window.verify_layout()?;
        } else {
            window.run(&state.done, list)?;
        }
    }
    Ok(state.accepted.get().then(|| state.rules.into_inner()))
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            SetWindowLongPtrW(
                window,
                GWLP_USERDATA,
                (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
            );
        }
        if message == WM_NCDESTROY {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            return DefWindowProcW(window, message, w, l);
        }
        let pointer = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Editor;
        if pointer.is_null() {
            return DefWindowProcW(window, message, w, l);
        }
        let state = &*pointer;
        match message {
            WM_COMMAND => {
                state.command(w & 0xffff, ((w >> 16) & 0xffff) as u16);
                return 0;
            }
            WM_CLOSE => {
                state.done.set(true);
                return 0;
            }
            DM_GETDEFID => return ((DC_HASDEFID as usize) << 16 | IDOK as usize) as isize,
            _ => {}
        }
        DefWindowProcW(window, message, w, l)
    }
}
