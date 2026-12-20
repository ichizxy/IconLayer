//! Compare two independently allocated command ranges. Never transplant a
//! command, offset, or popup handle from the standalone 7-Zip instance.
use super::*;

pub(super) struct Proof {
    parent: String,
    children: Vec<Entry>,
    action: Archive,
}

fn blocked(code: &'static str) -> String {
    println!("joint_blocked={code}");
    code.into()
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in super::super) struct Branch {
    pub(in super::super) child: HMENU,
    peer: u32,
    label: &'static str,
}

fn peer_label(name: &str) -> Option<&'static str> {
    if name.contains("火绒") {
        Some("huorong")
    } else if name.to_ascii_lowercase().contains("everything") {
        Some("everything")
    } else {
        None
    }
}

impl Branch {
    // Also called from the popup timer: read USER32 state only, without
    // reentering the provider to query canonical verbs.
    pub(in super::super) fn check_root(self, root: HMENU, count: u32) -> AppResult<()> {
        let id = FIRST + self.peer;
        layout::available(root, id, root).map_err(|_| blocked("peer_tree"))?;
        let n = unsafe { GetMenuItemCount(Some(root)) };
        if !(1..=4096).contains(&n) {
            return Err(blocked("peer_root"));
        }
        for pos in 0..n as u32 {
            let row = Entry::read(root, pos, count)?;
            if row.offset == Some(self.peer)
                && row.enabled
                && !row.special
                && row.child.is_invalid()
                && peer_label(&row.name) == Some(self.label)
            {
                return Ok(());
            }
        }
        Err(blocked("peer_changed"))
    }

    // The fixture groups only the archive branch. The second entrance
    // must still resolve directly from the projected root, not a hidden token.
    pub(in super::super) fn check_projection(
        self,
        list: &Catalog,
        shell: &Native,
    ) -> AppResult<()> {
        let count = list
            .rows
            .iter()
            .filter(|r| r.enabled() && r.lazy.is_none() && r.children.is_empty())
            .filter_map(|r| r.command)
            .filter(|&token| {
                matches!(list.resolve(shell, token),
                Ok(Choice::Native {offset, ..}) if offset == self.peer)
            })
            .count();
        if count != 1 {
            return Err(blocked("peer_projection"));
        }
        println!("peer_projected=1");
        Ok(())
    }

    pub(super) fn report(self) {
        println!("peer_entrance={} peer_invoked=0", self.label);
    }
}

fn check_target(root: HMENU, child: HMENU, offset: u32) -> AppResult<()> {
    layout::available(root, FIRST + offset, child).map_err(|_| blocked("target_tree"))
}

#[test]
fn reject_duplicate_in_other_branch() -> AppResult<()> {
    let root = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
    let page = || -> AppResult<HMENU> {
        let child = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
        unsafe {
            AppendMenuW(child.0, MF_STRING, FIRST as _, w!("command")).map_err(error)?;
            AppendMenuW(root.0, MF_POPUP, child.0.0 as _, w!("page")).map_err(error)?;
        }
        let handle = child.0;
        std::mem::forget(child); // root owns the attached submenu
        Ok(handle)
    };
    let target = page()?;
    check_target(root.0, target, 0)?;
    assert!(check_target(root.0, root.0, 0).is_err());
    page()?;
    assert!(check_target(root.0, target, 0).is_err());
    Ok(())
}

fn unique_target(rows: &[Entry], action: Archive) -> AppResult<u32> {
    let mut matches = rows
        .iter()
        .filter(|r| archive(r.raw.as_deref()) == Some(action));
    let row = matches.next().ok_or_else(|| blocked("target_missing"))?;
    if matches.next().is_some()
        || !row.enabled
        || row.special
        || !row.child.is_invalid()
        || rows.iter().filter(|r| r.id == row.id).count() != 1
    {
        return Err(blocked("target_invalid"));
    }
    row.offset.ok_or_else(|| blocked("target_range"))
}

impl Proof {
    pub(super) fn new(reference: &Native, action: Archive) -> AppResult<Self> {
        let roots = entries(reference)?;
        let mut pages = roots.iter().filter(|r| r.enabled && !r.child.is_invalid());
        let page = pages.next().ok_or_else(|| blocked("reference_missing"))?;
        if pages.next().is_some() || page.special {
            return Err(blocked("reference_invalid"));
        }
        let parent = page
            .raw
            .clone()
            .ok_or_else(|| blocked("reference_parent"))?;
        let children = level(page.child, &reference.context, reference.count)?;
        unique_target(&children, action)?;
        // Require independent corroboration beyond the requested verb.
        if !children.iter().any(|r| {
            r.enabled
                && r.raw
                    .as_deref()
                    .is_some_and(|v| v.starts_with("sevenzip") && archive(Some(v)) != Some(action))
        }) {
            return Err(blocked("reference_sibling"));
        }
        Ok(Self {
            parent,
            children,
            action,
        })
    }

    pub(super) fn verify(&self, shell: &Native, selected: Option<u32>) -> AppResult<Branch> {
        let roots = entries(shell)?;
        let mut pages = roots
            .iter()
            .filter(|r| r.raw.as_ref() == Some(&self.parent));
        let page = pages.next().ok_or_else(|| blocked("aggregate_parent"))?;
        if pages.next().is_some()
            || page.child.is_invalid()
            || page.special
            || !page.enabled
            || roots.iter().filter(|r| r.child == page.child).count() != 1
        {
            return Err(blocked("aggregate_invalid"));
        }
        let children = level(page.child, &shell.context, shell.count)?;
        if children.len() != self.children.len()
            || children.iter().zip(&self.children).any(|(a, b)| {
                a.raw != b.raw
                    || a.separator != b.separator
                    || a.special != b.special
                    || a.enabled != b.enabled
                    || a.child.is_invalid() != b.child.is_invalid()
            })
        {
            return Err(blocked("sequence"));
        }
        let offset = unique_target(&children, self.action)?;
        check_target(shell.popup.0, page.child, offset)?;
        if selected.is_some_and(|id| id != offset) || roots.iter().any(|r| r.offset == Some(offset))
        {
            return Err(blocked("target_offset"));
        }
        // Observe a separate enabled extension entrance, never invoke it.
        // Some installed providers (Huorong) expose no canonical verb.
        let root = shell.popup.0;
        for row in &roots {
            let Some(peer) = row.offset else { continue };
            if !row.enabled
                || row.special
                || !row.child.is_invalid()
                || row.verb.is_some()
                || roots.iter().filter(|other| other.id == row.id).count() != 1
                || children.iter().any(|c| c.id == row.id)
            {
                continue;
            }
            let Some(label) = peer_label(&row.name) else {
                continue;
            };
            if layout::available(root, row.id, root).is_ok() {
                return Ok(Branch {
                    child: page.child,
                    peer,
                    label,
                });
            }
        }
        Err(blocked("peer_missing"))
    }
}
