//! Known fixture deltas, then cancellation-only popup observations.
//! Never infer command ownership from a caption, a position or a matching ID.
use super::*;
use crate::shell::error;
use windows::core::w;

struct Menu(HMENU);

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

impl Menu {
    fn query() -> AppResult<Self> {
        let menu = Self(unsafe { CreatePopupMenu() }.map_err(error)?);
        unsafe {
            AppendMenuW(menu.0, MF_STRING, 11, w!("base")).map_err(error)?;
            AppendMenuW(menu.0, MF_STRING, 12, w!("extension")).map_err(error)?;
        }
        Ok(menu)
    }

    fn rewrite(&self) -> AppResult<()> {
        let child = Self(unsafe { CreatePopupMenu() }.map_err(error)?);
        unsafe {
            RemoveMenu(self.0, 0, MF_BYPOSITION).map_err(error)?;
            AppendMenuW(child.0, MF_STRING, 11, w!("base")).map_err(error)?;
            AppendMenuW(self.0, MF_POPUP, child.0.0 as usize, w!("group")).map_err(error)?;
            std::mem::forget(child); // parent now owns it
            ModifyMenuW(self.0, 0, MF_BYPOSITION | MF_STRING, 12, w!("alias")).map_err(error)?;
            let icon = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as _,
                fMask: MIIM_BITMAP,
                hbmpItem: HBMMENU_SYSTEM,
                ..Default::default()
            };
            SetMenuItemInfoW(self.0, 0, true, &icon).map_err(error)?;
            AppendMenuW(self.0, MF_OWNERDRAW, 13, None).map_err(error)?;
        }
        Ok(())
    }
}

#[derive(PartialEq)]
struct Leaf {
    id: u32,
    path: Vec<u32>,
    caption: Vec<u16>,
    bitmap: usize,
    custom: bool,
}

fn read(menu: HMENU, path: &mut Vec<u32>, out: &mut Vec<Leaf>) -> AppResult<()> {
    let count = unsafe { GetMenuItemCount(Some(menu)) };
    verify!((0..=4).contains(&count) && path.len() <= 1);
    for index in 0..count as u32 {
        let mut text = [0; 32];
        let mut item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as _,
            fMask: MIIM_STRING | MIIM_FTYPE | MIIM_ID | MIIM_SUBMENU | MIIM_BITMAP,
            cch: text.len() as _,
            dwTypeData: windows::core::PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(menu, index, true, &mut item) }.map_err(error)?;
        path.push(index);
        if item.hSubMenu.is_invalid() {
            verify!(item.cch < text.len() as u32);
            out.push(Leaf {
                id: item.wID,
                path: path.clone(),
                caption: text[..item.cch as usize].to_vec(),
                bitmap: item.hbmpItem.0 as usize,
                custom: item.fType.contains(MFT_OWNERDRAW),
            });
        } else {
            read(item.hSubMenu, path, out)?;
        }
        path.pop();
    }
    Ok(())
}

fn snapshot(menu: &Menu) -> AppResult<Vec<Leaf>> {
    let mut rows = Vec::new();
    read(menu.0, &mut vec![], &mut rows)?;
    Ok(rows)
}

fn fixtures() -> AppResult<()> {
    for case in ["query", "rewrite", "independent", "collision"] {
        let source = Menu::query()?;
        let before = snapshot(&source)?;
        verify!(before.len() == 2 && before[0].id == 11 && before[1].id == 12);
        let replacement = matches!(case, "independent" | "collision")
            .then(Menu::query)
            .transpose()?;
        let observed = replacement.as_ref().unwrap_or(&source);
        if matches!(case, "rewrite" | "independent") {
            observed.rewrite()?;
        }
        let after = snapshot(observed)?;
        let same = source.0 == observed.0;
        let original_changed = snapshot(&source)? != before;
        let (mut renamed, mut icons, mut moved, mut grouped, mut added, mut special) =
            (0, 0, 0, 0, 0, 0);
        // ID joins describe only the known synthetic provider.
        for row in &after {
            special += usize::from(row.custom);
            if let Some(old) = before.iter().find(|r| r.id == row.id) {
                renamed += usize::from(old.caption != row.caption);
                icons += usize::from(old.bitmap != row.bitmap);
                moved += usize::from(old.path != row.path);
                grouped += usize::from(old.path.len() < row.path.len());
            } else {
                added += 1;
            }
        }
        println!(
            r#"{{"fixture":"{case}","same_handle":{same},"source_changed":{original_changed},"renamed":{renamed},"icons":{icons},"moved":{moved},"grouped":{grouped},"added":{added},"owner_draw":{special},"shown":false,"commands":0}}"#
        );
        verify!(same == replacement.is_none() && original_changed == (case == "rewrite"));
        if matches!(case, "rewrite" | "independent") {
            verify!([renamed, icons, moved, grouped, added, special] == [1, 1, 2, 1, 1, 1]);
            verify!(after.len() == 3 && after[2].custom && after[2].id == 13);
        } else {
            verify!(before == after);
        }
    }
    Ok(())
}

pub(super) fn run() -> AppResult<()> {
    verify!(isolated());
    for (stage, study) in [
        ("owned_hmenu", fixtures as fn() -> AppResult<()>),
        ("management_pair", shell_view::extension_pair),
    ] {
        println!(r#"{{"experiment":"extensions","stage":"{stage}","status":"start"}}"#);
        let result = study();
        let status = if result.is_ok() {
            "complete"
        } else {
            "incomplete"
        };
        println!(r#"{{"experiment":"extensions","stage":"{stage}","status":"{status}"}}"#);
        result?;
    }
    Ok(())
}
