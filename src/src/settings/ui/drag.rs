//! Use TreeView's own drag threshold, insertion line, and folder highlight.
//! Only take capture after TVN_BEGINDRAG; checkbox and disclosure clicks
//! remain ordinary native clicks.
use super::*;
use edit::{Destination, descendant, next};
use tree::{Kind, Row};

pub(super) const SCROLL: usize = 1;

fn point(l: LPARAM) -> POINT {
    POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}

pub(super) fn item_rect(tree: HWND, handle: isize) -> Option<RECT> {
    let mut r = RECT::default();
    // TVM_GETITEMRECT takes an HTREEITEM in the first pointer-sized bytes.
    unsafe {
        (&raw mut r).cast::<isize>().write_unaligned(handle);
    }
    (send(tree, TVM_GETITEMRECT, 1, (&raw mut r) as isize) != 0).then_some(r)
}

fn hit(tree: HWND, pt: POINT) -> isize {
    let mut info = TVHITTESTINFO {
        pt,
        ..Default::default()
    };
    send(tree, TVM_HITTEST, 0, (&raw mut info) as isize)
}

#[derive(Clone, Copy)]
struct DropSite {
    dest: Destination,
    highlight: isize,
    line: isize,
    after: bool,
}

fn site(rows: &[Row], source: usize, i: usize, y: i32, bounds: RECT) -> Option<DropSite> {
    let row = &rows[i];
    if descendant(rows, Some(i), source) {
        return None;
    }
    if rows[source].origin.as_ref() == Some(&row.key) {
        return Some(DropSite {
            dest: Destination {
                parent: None,
                before: None,
            },
            highlight: row.handle,
            line: 0,
            after: false,
        });
    }
    if row.kind.native() {
        return None;
    }
    let margin = (bounds.bottom - bounds.top) / 4;
    if row.kind == Kind::Folder && y >= bounds.top + margin && y < bounds.bottom - margin {
        return Some(DropSite {
            dest: Destination {
                parent: Some(i),
                before: None,
            },
            highlight: row.handle,
            line: 0,
            after: false,
        });
    }
    if rows[source].kind.leaf() && row.parent.is_none() {
        return None;
    }
    let after = y >= (bounds.top + bounds.bottom) / 2;
    let before = if after { next(rows, i) } else { Some(i) };
    Some(DropSite {
        dest: Destination {
            parent: row.parent,
            before,
        },
        highlight: 0,
        line: row.handle,
        after,
    })
}

impl Dialog {
    pub(super) fn context_menu(&self, l: LPARAM) -> AppResult<()> {
        let tree = child(self.hwnd, TREE);
        let at = if l.0 == -1 {
            let Some(i) = self.selected() else {
                return Ok(());
            };
            let Some(r) = item_rect(tree, self.rows.borrow()[i].handle) else {
                return Ok(());
            };
            let mut pt = POINT {
                x: r.left,
                y: r.bottom,
            };
            unsafe { ClientToScreen(tree, &mut pt) }
                .ok()
                .map_err(error)?;
            pt
        } else {
            let mut pt = point(l);
            unsafe { ScreenToClient(tree, &mut pt) }
                .ok()
                .map_err(error)?;
            let h = hit(tree, pt);
            if h == 0 {
                return Ok(());
            }
            send(tree, TVM_SELECTITEM, TVGN_CARET as usize, h);
            point(l)
        };
        self.context(at)
    }

    pub(super) fn begin_drag(&self, handle: isize) -> AppResult<()> {
        let Some(i) = self.index(handle) else {
            return Ok(());
        };
        if self.rows.borrow()[i].kind.fixed() {
            return self.message("此项的位置由原菜单管理".into());
        }
        let tree = child(self.hwnd, TREE);
        send(tree, TVM_SELECTITEM, TVGN_CARET as usize, handle);
        unsafe {
            SetCapture(self.hwnd);
            if GetCapture() == self.hwnd {
                self.drag.set(Some(i));
                SetTimer(Some(self.hwnd), SCROLL, 125, None);
            }
        }
        Ok(())
    }

    pub(super) fn cancel_drag(&self) {
        if self.drag.take().is_none() {
            return;
        }
        let tree = child(self.hwnd, TREE);
        self.drag_at.take();
        send(tree, TVM_SETINSERTMARK, 0, 0);
        send(tree, TVM_SELECTITEM, TVGN_DROPHILITE as usize, 0);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), SCROLL);
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
                SetCursor(LoadCursorW(None, IDC_ARROW).ok());
            }
        }
    }

    pub(super) fn scroll_drag(&self) -> AppResult<()> {
        let Some(l) = self.drag_at.get() else {
            return Ok(());
        };
        let tree = child(self.hwnd, TREE);
        let mut area = RECT::default();
        let mut pt = point(l);
        unsafe {
            GetClientRect(tree, &mut area).map_err(error)?;
            MapWindowPoints(Some(self.hwnd), Some(tree), std::slice::from_mut(&mut pt));
        }
        if pt.x < 0 || pt.x >= area.right {
            return Ok(());
        }
        let edge = self.look.borrow().layout.px(12);
        let line = if (-edge..edge).contains(&pt.y) {
            SB_LINEUP
        } else if (area.bottom - edge..area.bottom + edge).contains(&pt.y) {
            SB_LINEDOWN
        } else {
            return Ok(());
        };
        send(tree, WM_VSCROLL, line.0 as usize, 0);
        self.drag_to(l, false)
    }

    fn drop_site(&self, tree: HWND, source: usize, pt: POINT) -> Option<DropSite> {
        let mut area = RECT::default();
        unsafe { GetClientRect(tree, &mut area) }.ok()?;
        if pt.x < 0 || pt.x >= area.right || pt.y < 0 || pt.y >= area.bottom {
            return None;
        }
        let handle = hit(tree, pt);
        let rows = self.rows.borrow();
        if handle == 0 {
            if rows[source].kind.leaf() {
                return None;
            }
            // The empty part of the control is the end of the menu root.
            let last = rows
                .iter()
                .rev()
                .find(|r| r.parent.is_none() && !r.kind.native() && r.handle != 0)?;
            if pt.y < item_rect(tree, last.handle)?.bottom {
                return None;
            }
            return Some(DropSite {
                dest: Destination {
                    parent: None,
                    before: None,
                },
                highlight: 0,
                line: last.handle,
                after: true,
            });
        }
        let i = self.index(handle)?;
        site(&rows, source, i, pt.y, item_rect(tree, handle)?)
    }

    pub(super) fn drag_to(&self, l: LPARAM, release: bool) -> AppResult<()> {
        let Some(i) = self.drag.get() else {
            return Ok(());
        };
        let tree = child(self.hwnd, TREE);
        let mut pt = point(l);
        unsafe {
            MapWindowPoints(Some(self.hwnd), Some(tree), std::slice::from_mut(&mut pt));
        }
        let site = self.drop_site(tree, i, pt);
        if release {
            self.cancel_drag();
            if let Some(site) = site {
                self.move_row(i, site.dest)?;
            }
            return Ok(());
        }
        self.drag_at.set(Some(l));
        let cursor = if site.is_some() { IDC_ARROW } else { IDC_NO };
        unsafe {
            SetCursor(LoadCursorW(None, cursor).ok());
        }
        send(
            tree,
            TVM_SETINSERTMARK,
            site.is_some_and(|s| s.after) as usize,
            site.map_or(0, |s| s.line),
        );
        send(
            tree,
            TVM_SELECTITEM,
            TVGN_DROPHILITE as usize,
            site.map_or(0, |s| s.highlight),
        );
        Ok(())
    }
}
