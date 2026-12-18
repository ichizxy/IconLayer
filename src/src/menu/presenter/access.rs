//! MSAA simple children: child zero is the popup, row IDs start at one.
//! A client can retain the COM interface after the HWND has gone away. It
//! must never retain a command, the session itself or a reusable live HWND.
use super::layout::Panel;
use crate::model::{Point, Rect};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            Com::*,
            Variant::{VARIANT, VT_I4},
        },
        UI::{Accessibility::*, Controls::*, WindowsAndMessaging::*},
    },
    core::{BSTR, GUID, Interface, PCWSTR, Result, implement},
};

pub(super) const ACTION: u32 = WM_APP + 0x5a1;

#[derive(Clone)]
struct Node {
    name: String,
    shortcut: String,
    radio: bool,
    role: u32,
    state: u32,
    bounds: Option<Rect>,
}

pub(super) struct Tree {
    hwnd: HWND,
    nodes: Vec<Node>,
    focus: Option<usize>,
}

impl Tree {
    pub fn new(hwnd: HWND, panel: &Panel, title: String) -> Self {
        let mut nodes = vec![Node {
            name: title,
            shortcut: String::new(),
            radio: false,
            role: ROLE_SYSTEM_MENUPOPUP,
            state: 0,
            bounds: Some(panel.layout.area),
        }];
        nodes.extend(panel.rows.iter().map(|row| {
            let (name, key) = row.caption();
            let hint = row.accelerator;
            Node {
                name,
                radio: row.radio,
                shortcut: if hint.is_empty() {
                    key.map_or_else(String::new, |c| format!("Alt+{c}"))
                } else {
                    hint.to_owned()
                },
                role: if row.separator() {
                    ROLE_SYSTEM_SEPARATOR
                } else {
                    ROLE_SYSTEM_MENUITEM
                },
                state: 0,
                bounds: None,
            }
        }));
        Self {
            hwnd,
            nodes,
            focus: None,
        }
    }

    pub fn update(&mut self, panel: &Panel, expanded: bool) {
        // Match the CHILDID_SELF focus event emitted when opening or
        // scrolling a page without a highlighted item.
        self.focus = (!expanded).then(|| panel.layout.selected.map_or(0, |id| id + 1));
        self.nodes[0].state = STATE_SYSTEM_FOCUSABLE.0
            | if self.focus == Some(0) {
                STATE_SYSTEM_FOCUSED
            } else {
                0
            };
        for (i, row) in panel.rows.iter().enumerate() {
            let node = &mut self.nodes[i + 1];
            node.bounds = panel.layout.bounds(i);
            node.state = if node.bounds.is_none() {
                STATE_SYSTEM_OFFSCREEN.0
            } else {
                0
            };
            if row.separator() {
                continue;
            }
            node.state |= if row.enabled() {
                STATE_SYSTEM_FOCUSABLE.0 | STATE_SYSTEM_SELECTABLE
            } else {
                STATE_SYSTEM_UNAVAILABLE.0
            };
            if row.checked {
                node.state |= STATE_SYSTEM_CHECKED;
            }
            if row.default_item {
                node.state |= STATE_SYSTEM_DEFAULT;
            }
            let selected = panel.layout.selected == Some(i);
            if selected {
                node.state |= STATE_SYSTEM_SELECTED;
                if !expanded {
                    node.state |= STATE_SYSTEM_FOCUSED;
                }
            }
            if row.submenu() {
                node.state |= STATE_SYSTEM_HASPOPUP;
                node.state |= if expanded && selected {
                    STATE_SYSTEM_EXPANDED
                } else {
                    STATE_SYSTEM_COLLAPSED
                };
            }
        }
    }
}

pub(super) fn object(tree: &Rc<RefCell<Tree>>, w: WPARAM) -> LRESULT {
    let object: IAccessible = Provider {
        tree: Rc::downgrade(tree),
    }
    .into();
    unsafe { LresultFromObject(&IAccessible::IID, w, &object) }
}

pub(super) fn notify(hwnd: HWND, event: u32, index: Option<usize>) {
    unsafe {
        NotifyWinEvent(
            event,
            hwnd,
            OBJID_CLIENT.0,
            index.map_or(0, |i| i as i32 + 1),
        )
    }
}

pub(super) fn query(hwnd: HWND, id: OBJECT_IDENTIFIER) -> Result<IAccessible> {
    let mut raw = std::ptr::null_mut();
    unsafe {
        AccessibleObjectFromWindow(hwnd, id.0 as u32, &IAccessible::IID, &mut raw)?;
        if raw.is_null() {
            return Err(E_NOINTERFACE.into());
        }
        Ok(IAccessible::from_raw(raw))
    }
}

// This provider and its weak Rc are owned by the window STA. Request the
// standard COM proxy instead of the macro's default free-threaded marshaler.
#[implement(IAccessible, Agile = false)]
struct Provider {
    tree: Weak<RefCell<Tree>>,
}

fn id(child: &VARIANT) -> Result<usize> {
    if child.vt() != VT_I4 {
        return Err(E_INVALIDARG.into());
    }
    i32::try_from(child)?
        .try_into()
        .map_err(|_| E_INVALIDARG.into())
}

impl Provider_Impl {
    fn read<T>(&self, f: impl FnOnce(&Tree) -> T) -> Result<T> {
        let tree = self.tree.upgrade().ok_or(CO_E_OBJNOTCONNECTED)?;
        let data = tree.try_borrow().map_err(|_| E_FAIL)?;
        Ok(f(&data))
    }

    fn node(&self, child: &VARIANT) -> Result<Node> {
        let index = id(child)?;
        self.read(|t| t.nodes.get(index).cloned())?
            .ok_or_else(|| E_INVALIDARG.into())
    }

    fn post(&self, child: &VARIANT, invoke: bool) -> Result<()> {
        if self.node(child)?.state & STATE_SYSTEM_SELECTABLE == 0 {
            return Err(E_ACCESSDENIED.into());
        }
        let hwnd = self.read(|t| t.hwnd)?;
        unsafe {
            PostMessageW(
                Some(hwnd),
                ACTION,
                WPARAM(id(child)? - 1),
                LPARAM(invoke as _),
            )
        }
    }
}

impl IDispatch_Impl for Provider_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        Err(E_NOTIMPL.into())
    }
    fn GetIDsOfNames(
        &self,
        _: *const GUID,
        _: *const PCWSTR,
        _: u32,
        _: u32,
        _: *mut i32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Invoke(
        &self,
        _: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        _: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IAccessible_Impl for Provider_Impl {
    fn accParent(&self) -> Result<IDispatch> {
        query(self.read(|t| t.hwnd)?, OBJID_WINDOW)?.cast()
    }
    fn accChildCount(&self) -> Result<i32> {
        self.read(|t| t.nodes.len() as i32 - 1)
    }
    fn get_accChild(&self, child: &VARIANT) -> Result<IDispatch> {
        self.node(child)?;
        Err(S_FALSE.into())
    }
    fn get_accName(&self, child: &VARIANT) -> Result<BSTR> {
        Ok(self.node(child)?.name.into())
    }
    fn get_accRole(&self, child: &VARIANT) -> Result<VARIANT> {
        Ok((self.node(child)?.role as i32).into())
    }
    fn get_accState(&self, child: &VARIANT) -> Result<VARIANT> {
        Ok((self.node(child)?.state as i32).into())
    }
    fn get_accKeyboardShortcut(&self, child: &VARIANT) -> Result<BSTR> {
        Ok(self.node(child)?.shortcut.into())
    }
    fn accFocus(&self) -> Result<VARIANT> {
        self.read(|t| t.focus.map(|i| (i as i32).into()).unwrap_or_default())
    }
    fn accSelection(&self) -> Result<VARIANT> {
        self.read(|t| {
            t.nodes
                .iter()
                .position(|node| node.state & STATE_SYSTEM_SELECTED != 0)
                .map(|i| (i as i32).into())
                .unwrap_or_default()
        })
    }
    fn get_accDefaultAction(&self, child: &VARIANT) -> Result<BSTR> {
        let state = self.node(child)?.state;
        if state & STATE_SYSTEM_SELECTABLE == 0 {
            return Ok(BSTR::new());
        }
        Ok(if state & STATE_SYSTEM_HASPOPUP != 0 {
            "展开"
        } else {
            "执行"
        }
        .into())
    }
    fn accSelect(&self, flags: i32, child: &VARIANT) -> Result<()> {
        if flags == 0 || flags as u32 & !(SELFLAG_TAKEFOCUS | SELFLAG_TAKESELECTION) != 0 {
            return Err(E_INVALIDARG.into());
        }
        self.post(child, false)
    }
    fn accDoDefaultAction(&self, child: &VARIANT) -> Result<()> {
        self.post(child, true)
    }
    fn accLocation(
        &self,
        left: *mut i32,
        top: *mut i32,
        width: *mut i32,
        height: *mut i32,
        child: &VARIANT,
    ) -> Result<()> {
        if [left, top, width, height].iter().any(|p| p.is_null()) {
            return Err(E_POINTER.into());
        }
        let r = self.node(child)?.bounds.unwrap_or_default();
        unsafe {
            *left = r.left;
            *top = r.top;
            *width = r.right - r.left;
            *height = r.bottom - r.top;
        }
        Ok(())
    }
    fn accNavigate(&self, direction: i32, start: &VARIANT) -> Result<VARIANT> {
        let current = id(start)? as i32;
        let last = self.accChildCount()?;
        if current > last {
            return Err(E_INVALIDARG.into());
        }
        let end = match direction as u32 {
            NAVDIR_FIRSTCHILD if current == 0 => 1,
            NAVDIR_LASTCHILD if current == 0 => last,
            NAVDIR_DOWN | NAVDIR_NEXT if current > 0 => current + 1,
            NAVDIR_UP | NAVDIR_PREVIOUS if current > 0 => current - 1,
            _ => 0,
        };
        Ok(if (1..=last).contains(&end) {
            end.into()
        } else {
            VARIANT::default()
        })
    }
    fn accHitTest(&self, x: i32, y: i32) -> Result<VARIANT> {
        self.read(|t| {
            t.nodes
                .iter()
                .rposition(|n| n.bounds.is_some_and(|r| r.contains(Point { x, y })))
                .map(|i| (i as i32).into())
                .unwrap_or_default()
        })
    }
    fn get_accValue(&self, _: &VARIANT) -> Result<BSTR> {
        Err(S_FALSE.into())
    }
    fn get_accDescription(&self, child: &VARIANT) -> Result<BSTR> {
        // MSAA has no radio-menu-item role. Preserve menu navigation and
        // expose the choice type separately from checked and highlighted.
        if self.node(child)?.radio {
            return Ok("单选菜单项".into());
        }
        Err(S_FALSE.into())
    }
    fn get_accHelp(&self, _: &VARIANT) -> Result<BSTR> {
        Err(S_FALSE.into())
    }
    fn get_accHelpTopic(&self, _: *mut BSTR, _: &VARIANT) -> Result<i32> {
        Err(E_NOTIMPL.into())
    }
    fn put_accName(&self, _: &VARIANT, _: &BSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn put_accValue(&self, _: &VARIANT, _: &BSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
