//! A skin may dispose of its own popup at UNINIT. Reconcile its stamped
//! leaf with the live projection before allowing that display to disappear.
use super::*;
use crate::menu::layout::Lineage;

const INVALID: &str = "菜单选择无法复核";

pub(super) struct Receipt {
    pub path: Lineage,
    pub menu: HMENU,
    pub closed: bool,
}

fn slot(menu: HMENU, position: u32) -> AppResult<MENUITEMINFOW> {
    let mut item = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_DATA | MIIM_FTYPE | MIIM_ID | MIIM_STATE,
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, position, true, &mut item) }.map_err(error)?;
    Ok(item)
}

// WM_MENUSELECT names a specific popup. Never search recursively by ID:
// a previously visited sibling may carry a matching ID in its own subtree.
fn displayed_slot(menu: HMENU, id: u32) -> AppResult<MENUITEMINFOW> {
    for pos in 0..unsafe { GetMenuItemCount(Some(menu)) } {
        let item = slot(menu, pos as u32)?;
        if item.wID == id && !item.fType.contains(MFT_SEPARATOR) {
            return Ok(item);
        }
    }
    Err(INVALID.into())
}

impl Tree {
    pub(super) fn log(&self, event: &str, id: u32, ok: bool) {
        if self.trace {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "mirror-menu {event} id={id} ok={ok}");
        }
    }

    pub(super) fn binding(&self, id: u32) -> AppResult<&Binding> {
        self.commands
            .get(id.wrapping_sub(1) as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| "未知的菜单命令".into())
    }

    pub(super) fn witness(&self, menu: HMENU, id: u32) -> AppResult<Receipt> {
        let key = self.binding(id);
        let item = displayed_slot(menu, id);
        let active = self.active.contains(&menu);
        if self.trace {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "mirror-menu display id={id} bound={} live={} active={active} found={} count={}",
                key.is_ok(),
                unsafe { IsMenu(menu) }.as_bool(),
                item.is_ok(),
                unsafe { GetMenuItemCount(Some(menu)) }
            );
        }
        let key = key?;
        let item = item?;
        let path = Lineage::displayed(self.root, menu, id);
        let stamped = item.dwItemData == key.stamp;
        let source = key.valid(id);
        if self.trace {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "mirror-menu witness id={id} direct={} unique={} source={source} stamp={stamped} drawn={} highlight={}",
                menu == key.menu,
                path.is_ok(),
                item.fType.contains(MFT_OWNERDRAW),
                item.fState.contains(MFS_HILITE)
            );
        }
        let path = path?;
        // A static page stays attached after UNINIT. Only INIT authorizes
        // a new witness; a previously issued receipt survives normal close.
        if !active || !source || !stamped || path.parent != key.menu {
            return Err(INVALID.into());
        }
        Ok(Receipt {
            path,
            menu,
            closed: false,
        })
    }
}

impl Binding {
    fn valid(&self, id: u32) -> bool {
        slot(self.menu, self.position)
            .is_ok_and(|item| item.wID == id && item.dwItemData == self.stamp)
    }
}

impl Receipt {
    pub(super) fn valid(&self, tree: &Tree) -> bool {
        let id = self.path.id;
        let Ok(key) = tree.binding(id) else {
            return false;
        };
        if !key.valid(id) {
            return false;
        }
        if self.closed && !unsafe { IsMenu(self.menu) }.as_bool() {
            return self.path.verify(tree.root, false).is_ok();
        }
        Lineage::displayed(tree.root, self.menu, id).is_ok_and(|p| p == self.path)
            && displayed_slot(self.menu, id).is_ok_and(|item| item.dwItemData == key.stamp)
    }
}
