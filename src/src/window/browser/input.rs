use super::*;
use crate::window::input::{mods, mouse_mods};
use crate::{
    command::{Action, input::pointer::Pointer},
    operations::{Command, create::Kind},
    render::Editing,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    File(usize),
    Button(Link),
    Column(Sort),
    Divider,
    Pan,
    Body,
}

pub(super) struct Press {
    pub tab: TabId,
    pub band: Option<Rect>,
    at: Point,
    target: Target,
    right: bool,
    click: Option<state::mouse::ShelfClick>,
    before: BTreeSet<usize>,
    alone: bool,
}

impl Browser {
    pub(in crate::window) fn lost_capture(&mut self) {
        self.press = None;
    }
}

impl Page {
    fn select(&mut self, i: usize, keys: Mods) {
        if !keys.ctrl {
            self.selected.clear();
        }
        if keys.shift
            && let Some(a) = self.anchor
            && let (Some(start), Some(end)) = (
                self.order.iter().position(|&x| x == a),
                self.order.iter().position(|&x| x == i),
            )
        {
            self.selected
                .extend(&self.order[start.min(end)..=start.max(end)]);
        } else {
            if !keys.ctrl || !self.selected.remove(&i) {
                self.selected.insert(i);
            }
            self.anchor = Some(i);
        }
        self.cursor = Some(i);
    }

    fn key_move(&mut self, f: &PanelFrame, key: VIRTUAL_KEY, keys: Mods) {
        if self.order.is_empty() {
            return;
        }
        let current = self
            .cursor
            .and_then(|i| self.order.iter().position(|&x| x == i));
        let first = f.slots.first();
        let columns = f.style.layout == Shape::Columns;
        let count = f
            .slots
            .iter()
            .take_while(|s| {
                first.is_some_and(|a| {
                    if columns {
                        a.bounds.left == s.bounds.left
                    } else {
                        a.bounds.top == s.bounds.top
                    }
                })
            })
            .count()
            .max(1);
        let stride = if columns == matches!(key, VK_LEFT | VK_RIGHT) {
            count
        } else {
            1
        };
        let last = self.order.len() - 1;
        let next = match key {
            VK_HOME => 0,
            VK_END => last,
            _ if current.is_none() => 0,
            VK_LEFT | VK_UP => current.unwrap().saturating_sub(stride),
            _ => (current.unwrap() + stride).min(last),
        };
        self.select(self.order[next], keys);
        self.offset = f.file_scroll_to(next);
    }
}

impl State {
    pub(in crate::window) fn directory_cursor(&self, p: Point) -> Option<windows::core::PCWSTR> {
        self.file_hit(p).map(|(_, hit)| match hit {
            Target::Divider => IDC_SIZEWE,
            Target::Column(_) | Target::Pan | Target::Button(_) => IDC_HAND,
            _ => IDC_ARROW,
        })
    }

    fn file_hit(&self, p: Point) -> Option<(TabId, Target)> {
        if !self.desktop.view().visible {
            return None;
        }
        let board = &self.desktop.board;
        let hit = board.hit(p)?;
        let f = board.frames().iter().find(|f| f.id == hit.panel)?;
        if f.collapsed || f.grip.contains(p) || matches!(hit.part, Part::Resize { .. }) {
            return None;
        }
        let view = self.canvas.directories.get(&f.active)?;
        if view.frame.id != hit.panel || view.frame.bounds != f.bounds {
            return None;
        }
        let target = if let Some(button) = view
            .navigation
            .buttons
            .iter()
            .find(|b| b.bounds.contains(p))
        {
            if button.enabled {
                Target::Button(button.link)
            } else {
                Target::Body
            }
        } else {
            match view.frame.hit(p)?.part {
                Part::Item(id) => Target::File(id),
                Part::Column(s) => Target::Column(s),
                Part::Divider(_) => Target::Divider,
                Part::Pan => Target::Pan,
                _ => Target::Body,
            }
        };
        Some((f.active, target))
    }

    fn directory_down(&mut self, p: Point, pointer: Pointer, double: bool) -> bool {
        let (right, keys) = (pointer.right, pointer.keys);
        let Some((tab, target)) = self.file_hit(p) else {
            self.browser.focus = None;
            return false;
        };
        let item = if let Target::File(id) = target {
            Some(id)
        } else {
            None
        };
        let sole = self.browser.pages.get(&tab).is_some_and(|page| {
            page.selected.len() == 1
                && item
                    .and_then(|id| page.data.as_ref()?.index(id))
                    .is_some_and(|i| page.selected.contains(&i))
        });
        let click = self.shelf_click(
            item.map(|id| Editing::Directory(tab, id)),
            p,
            pointer,
            double,
            sole,
        );
        let Some(page) = self.browser.pages.get_mut(&tab) else {
            return false;
        };
        self.browser.focus = Some(tab);
        let mut alone = false;
        if let Target::File(id) = target {
            let Some(i) = page.data.as_ref().and_then(|d| d.index(id)) else {
                return true;
            };
            if page.selected.contains(&i) && (right || (!keys.ctrl && !keys.shift)) {
                alone = !right;
                page.cursor = Some(i);
            } else {
                page.select(i, keys);
            }
        } else if target == Target::Body && !keys.ctrl {
            page.selected.clear();
            page.cursor = None;
        }
        self.browser.press = Some(Press {
            tab,
            band: None,
            target,
            at: p,
            right,
            click,
            alone,
            before: if target == Target::Body {
                page.selected.clone()
            } else {
                Default::default()
            },
        });
        true
    }

    fn directory_move(&mut self, p: Point) -> Option<TabId> {
        self.browser.pointer = Some(p);
        let press = self.browser.press.as_mut()?;
        let page = self.browser.pages.get_mut(&press.tab)?;
        let f = &self.canvas.directories.get(&press.tab)?.frame;
        let moved = (p.x - press.at.x).abs().max((p.y - press.at.y).abs()) >= 4;
        if moved {
            press.click = None;
        }
        match press.target {
            Target::Pan => {
                if let Some(table) = f.details() {
                    page.pan = table.drag(press.at, p);
                }
            }
            Target::Body if !press.right && moved => {
                let r = Rect {
                    left: p.x.min(press.at.x),
                    right: p.x.max(press.at.x) + 1,
                    top: p.y.min(press.at.y),
                    bottom: p.y.max(press.at.y) + 1,
                };
                press.band = r.intersection(f.content);
                page.selected.clone_from(&press.before);
                if let Some(data) = &page.data
                    && let Some(band) = press.band
                {
                    for slot in &f.slots {
                        if band.overlaps(slot.bounds)
                            && let Some(i) = data.index(slot.id)
                        {
                            page.selected.insert(i);
                            page.cursor = Some(i);
                        }
                    }
                }
            }
            Target::File(_) if moved && !press.right && !page.config.read_only => {
                return Some(press.tab);
            }
            _ => {}
        }
        None
    }

    fn directory_wheel(&mut self, p: Point, delta: i32, horizontal: bool) -> bool {
        let Some((tab, _)) = self.file_hit(p) else {
            return false;
        };
        let f = &self.canvas.directories[&tab].frame;
        let Some(page) = self.browser.pages.get_mut(&tab) else {
            return false;
        };
        let step = (i64::from(f.style.wheel_distance) * i64::from(f.dpi) / 96).max(1);
        if horizontal && let Some(table) = f.details() {
            page.pan = (i64::from(table.offset) - step * i64::from(delta) / 120)
                .clamp(0, table.limit.into()) as i32;
        } else {
            let (offset, limit) = f.file_offset();
            page.offset = (offset - step * i64::from(delta)).clamp(0, limit);
        }
        true
    }
}

impl Surface {
    pub(in crate::window) fn enter_shelf_folder(&self, item: &Bound) -> HostResult<bool> {
        if !item.version.is_some_and(|v| v.is_directory() && v.local()) {
            return Ok(false);
        }
        let mut s = self.state.borrow_mut();
        let Some(id) = s.items().iter().position(|i| i.source == item.source) else {
            return Ok(false);
        };
        let board = &s.desktop.board;
        let Some(tab) = board.owner(id) else {
            return Ok(false);
        };
        let Some(t) = board
            .workspace()
            .panels
            .iter()
            .find(|p| p.active == tab)
            .map(|p| p.active_tab())
        else {
            return Ok(false);
        };
        if t.browse.external || t.browse.root.is_some() || board.slot(id).is_none() {
            return Ok(false);
        }
        let config = t.browse.clone();
        item.validate()?;
        let dest = reference(item)?;
        let page = s
            .browser
            .pages
            .entry(tab)
            .or_insert_with(|| Page::new(&config));
        page.visit(Some(dest), None);
        s.browser.focus = Some(tab);
        s.sync_directories();
        s.desktop.sync_board();
        Ok(true)
    }

    fn go(&self, tab: TabId, link: Link) {
        self.perform(Mode::Shelf, || {
            self.state.borrow_mut().navigate(tab, link)?;
            Ok(())
        });
    }

    fn directory_up(&self, press: Press, p: Point, client: Point, pointer: Pointer) {
        let tab = press.tab;
        if self.state.borrow().file_hit(p) != Some((tab, press.target)) {
            return;
        }
        if press.right {
            let mut pos = POINT {
                x: client.x,
                y: client.y,
            };
            if unsafe { ClientToScreen(self.hwnd, &mut pos) }.as_bool() {
                self.file_menu(tab, pos, matches!(press.target, Target::File(_)));
            }
            return;
        }
        match press.target {
            Target::Button(link) => self.go(tab, link),
            Target::Column(column) => self.perform(Mode::Shelf, || {
                let mut s = self.state.borrow_mut();
                let sort = if s.canvas.directories[&tab].frame.sort == Some(column) {
                    match column {
                        Sort::Name => Sort::NameDescending,
                        Sort::Type => Sort::TypeDescending,
                        Sort::Size => Sort::SizeDescending,
                        Sort::Modified => Sort::ModifiedAscending,
                        Sort::Extension => Sort::ExtensionDescending,
                        _ => column,
                    }
                } else {
                    column
                };
                s.apply_shelf_command(Shelf::SortPage(tab, Some(sort)), &[], p)?;
                Ok(())
            }),
            Target::File(id) => {
                if press.alone
                    && let Some(page) = self.state.borrow_mut().browser.pages.get_mut(&tab)
                    && let Some(i) = page.data.as_ref().and_then(|d| d.index(id))
                {
                    page.select(i, Mods::default());
                }
                let action = press.click.and_then(|click| {
                    let mut s = self.state.borrow_mut();
                    let page = s.browser.pages.get(&tab)?;
                    let i = page.data.as_ref()?.index(id)?;
                    if !page.selected.iter().copied().eq([i])
                        || (p.x - press.at.x).abs().max((p.y - press.at.y).abs()) >= 4
                    {
                        return None;
                    }
                    let read_only = page.config.read_only;
                    let action = s.finish_shelf_click(click, p, pointer)?;
                    (!read_only || action == Action::Open).then_some(action)
                });
                if let Some(action) = action {
                    self.file_action(tab, action);
                }
            }
            _ => {}
        }
    }

    fn directory_key(&self, key: VIRTUAL_KEY, repeated: bool) -> bool {
        let keys = mods();
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
        let s = self.state.borrow();
        let Some(tab) = s.browser.focus else {
            return false;
        };
        let Some(page) = s.browser.pages.get(&tab) else {
            return false;
        };
        if alt && matches!(key, VK_LEFT | VK_RIGHT | VK_UP) {
            drop(s);
            self.go(
                tab,
                if key == VK_LEFT {
                    Link::Back
                } else if key == VK_RIGHT {
                    Link::Forward
                } else {
                    Link::Up
                },
            );
            return true;
        }
        if page.current.is_none() {
            return false;
        }
        if key == VK_APPS || (keys.shift && key == VK_F10) {
            let Some(view) = s.canvas.directories.get(&tab) else {
                return true;
            };
            let at = page
                .cursor
                .and_then(|i| view.cells.get(&(page.data.as_ref()?.base + i)))
                .map_or(view.frame.content, |c| c.frame.bounds);
            let mut pos = POINT {
                x: at.left - s.layout.bounds.left,
                y: at.top - s.layout.bounds.top,
            };
            let selected = !page.selected.is_empty();
            drop(s);
            if unsafe { ClientToScreen(self.hwnd, &mut pos) }.as_bool() {
                self.file_menu(tab, pos, selected);
            }
            return true;
        }
        drop(s);
        let action = match key {
            VK_BACK => {
                self.go(tab, Link::Back);
                return true;
            }
            VK_F5 => {
                self.go(tab, Link::Retry);
                return true;
            }
            VK_ESCAPE => {
                self.go(tab, Link::Home);
                return true;
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END => {
                let mut s = self.state.borrow_mut();
                let State {
                    canvas, browser, ..
                } = &mut *s;
                if let (Some(page), Some(view)) =
                    (browser.pages.get_mut(&tab), canvas.directories.get(&tab))
                {
                    page.key_move(&view.frame, key, keys);
                }
                return true;
            }
            VK_A if keys.ctrl => {
                let mut s = self.state.borrow_mut();
                let page = s.browser.pages.get_mut(&tab).unwrap();
                page.selected.extend(&page.order);
                return true;
            }
            VK_RETURN if alt => Action::Properties,
            VK_RETURN => Action::Open,
            VK_F2 => Action::File(Command::Rename),
            VK_DELETE => Action::File(if keys.shift {
                Command::Permanent
            } else {
                Command::Recycle
            }),
            VK_C if keys.ctrl => Action::File(Command::Copy),
            VK_X if keys.ctrl => Action::File(Command::Cut),
            VK_V if keys.ctrl => Action::File(Command::Paste),
            VK_N if keys.ctrl && keys.shift => Action::New(Kind::Folder),
            VK_Z if keys.ctrl => Action::File(Command::Undo),
            VK_Y if keys.ctrl => Action::File(Command::Redo),
            _ => return false,
        };
        if !repeated {
            self.file_action(tab, action);
        }
        true
    }

    pub(in crate::window) fn directory_input(
        &self,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        p: Point,
        client: Point,
    ) -> bool {
        if self.controls != Controls::Interactive || self.state.borrow().browser.pages.is_empty() {
            return false;
        }
        let flags = w.0;
        match msg {
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL if msg == WM_MOUSEHWHEEL || !mouse_mods(flags).ctrl => {
                let Ok(at) = self.workspace_point(POINT {
                    x: client.x,
                    y: client.y,
                }) else {
                    return false;
                };
                let delta = (flags >> 16) as i16 as i32;
                self.state.borrow_mut().directory_wheel(
                    at,
                    if msg == WM_MOUSEHWHEEL { -delta } else { delta },
                    msg == WM_MOUSEHWHEEL || mouse_mods(flags).shift,
                )
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => {
                if self.state.borrow().mouse().held() {
                    return false;
                }
                let hit = self.state.borrow().file_hit(p);
                if hit.is_none() || matches!(hit, Some((_, Target::Divider))) {
                    self.state.borrow_mut().browser.focus = hit.map(|(tab, _)| tab);
                    return false;
                }
                // Focus acquisition may synchronously deliver KILLFOCUS to
                // the same HWND. Arm the click only after that handoff.
                unsafe {
                    if GetFocus() != self.hwnd {
                        let _ = SetFocus(Some(self.hwnd));
                    }
                }
                let right = matches!(msg, WM_RBUTTONDOWN | WM_RBUTTONDBLCLK);
                let pointer =
                    self.pointer(right, mouse_mods(flags), self.state.borrow().single_click);
                if self.activity.ready()
                    && self
                        .state
                        .borrow_mut()
                        .directory_down(p, pointer, msg == WM_LBUTTONDBLCLK)
                {
                    unsafe {
                        SetCapture(self.hwnd);
                        if GetCapture() != self.hwnd {
                            self.state.borrow_mut().browser.lost_capture();
                        }
                    }
                }
                true
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                let press = self.state.borrow_mut().browser.press.take();
                let Some(press) = press else { return false };
                unsafe {
                    let _ = ReleaseCapture();
                }
                if press.right == (msg == WM_RBUTTONUP) {
                    let pointer = self.pointer(
                        press.right,
                        mouse_mods(flags),
                        self.state.borrow().single_click,
                    );
                    self.directory_up(press, p, client, pointer);
                }
                true
            }
            WM_MOUSEMOVE => {
                if self.state.borrow().mouse().held() {
                    return false;
                }
                let old = self.state.borrow().browser.pointer;
                let drag = self.state.borrow_mut().directory_move(p);
                if let Some(tab) = drag {
                    self.file_drag(tab);
                    return true;
                }
                let s = self.state.borrow();
                if s.browser.press.is_some() {
                    return true;
                }
                let changed = s.file_hit(p) != old.and_then(|p| s.file_hit(p));
                drop(s);
                if changed {
                    self.redraw();
                }
                false
            }
            WM_MOUSELEAVE => {
                self.state.borrow_mut().browser.pointer = None;
                false
            }
            WM_XBUTTONUP => {
                let tab = self.state.borrow().file_hit(p).map(|h| h.0);
                if let Some(tab) = tab {
                    self.go(
                        tab,
                        if flags >> 16 == 1 {
                            Link::Back
                        } else {
                            Link::Forward
                        },
                    );
                    return true;
                }
                false
            }
            WM_CONTEXTMENU if l.0 == -1 && self.state.borrow().browser.focus.is_some() => {
                self.directory_key(VK_APPS, false)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if self.state.borrow().browser.press.is_some() => {
                if w.0 == VK_ESCAPE.0 as usize {
                    self.state.borrow_mut().browser.press = None;
                    self.release();
                }
                true
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                self.directory_key(VIRTUAL_KEY(w.0 as u16), l.0 & (1 << 30) != 0)
            }
            _ => false,
        }
    }
}
