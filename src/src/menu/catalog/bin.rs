//! The Shell's `empty` state can be stale outside Explorer. Borrow only
//! the unique root slot's presentation. Its offset is never dispatched.
use super::*;

// Outside QueryContextMenu's range and file actions.
pub(in crate::menu) const EMPTY_BIN: u32 = 0x8400;

pub(in crate::menu) struct EmptyBin {
    pub(in crate::menu) source: u32,
    label: String,
    enabled: bool,
    token: Box<u8>,
}

impl EmptyBin {
    pub(in crate::menu) fn attach(shell: &Native, enabled: bool) -> AppResult<Option<Self>> {
        let root = shell.popup.0;
        let rows = entries(shell)?;
        let Some((pos, row)) = rows
            .iter()
            .enumerate()
            .find(|(pos, row)| row.verb == Some("empty") && unique(&rows, *pos).is_some())
        else {
            return Ok(None);
        };
        let source = row.id;
        if layout::plain_slot(root, source, EMPTY_BIN)? != Some(pos as u32) {
            return Ok(None);
        }
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_STATE | MIIM_ID | MIIM_BITMAP,
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(root, pos as u32, true, &mut info) }.map_err(error)?;
        if info.wID != source || info.fState.contains(MFS_DEFAULT) || info.hbmpItem.0 as isize == -1
        // HBMMENU_CALLBACK needs provider drawing.
        {
            return Ok(None);
        }
        let token = Box::new(0);
        // Replace the command and its state together, leaving the native
        // localized label, mnemonic, bitmap and position untouched.
        info.fMask = MIIM_STATE | MIIM_ID | MIIM_DATA;
        info.wID = EMPTY_BIN;
        info.dwItemData = (&*token as *const u8) as usize;
        if enabled {
            info.fState &= !(MFS_DISABLED | MFS_GRAYED);
        } else {
            info.fState |= MFS_GRAYED;
        }
        unsafe { SetMenuItemInfoW(root, pos as u32, true, &info) }.map_err(error)?;
        Ok(Some(Self {
            source,
            label: row.name.clone(),
            enabled,
            token,
        }))
    }

    pub(super) fn matches(&self, row: &Entry) -> bool {
        row.id == EMPTY_BIN
            && row.data == self.token()
            && row.name == self.label
            && row.enabled == self.enabled
    }

    pub(in crate::menu) fn token(&self) -> usize {
        (&*self.token as *const u8) as usize
    }

    pub(in crate::menu) fn binding(shell: &Native) -> AppResult<&Self> {
        let bin = shell
            .empty
            .as_ref()
            .filter(|bin| bin.enabled)
            .ok_or("未授权清空回收站")?;
        if verb(&shell.context, shell.offset(bin.source)?) != Some("empty") {
            return Err("清空回收站命令已改变".into());
        }
        Ok(bin)
    }

    pub(in crate::menu) fn verify(shell: &Native) -> AppResult<()> {
        let bin = Self::binding(shell)?;
        let rows = entries(shell)?;
        if rows.iter().any(|row| row.verb == Some("empty"))
            || !layout::plain_slot(shell.popup.0, EMPTY_BIN, bin.source)?
                .and_then(|pos| rows.get(pos as usize))
                .is_some_and(|row| bin.matches(row))
        {
            return Err("清空回收站菜单已改变".into());
        }
        Ok(())
    }
}
