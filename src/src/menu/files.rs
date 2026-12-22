//! Restricted surfaces redirect file intents locally. Live projections leave
//! file commands and availability entirely with their original provider.
use super::*;
use crate::command::FileTarget;
use crate::operations::{Command, Operations};
use file_policy::menu::{self as file_menu, Change, Provider as FileVerb};
pub(super) use file_policy::menu::{command, prohibited};
use windows::core::HSTRING;

#[cfg(test)]
mod bin_tests;

#[test]
fn provider_verbs_cannot_request_permanent_deletion() {
    assert_eq!(command("delete"), Some(Command::Recycle));
    assert_eq!(command("permanent"), None);
    assert_eq!(command("Shift+Del"), None);
}

pub(super) struct Policy {
    pub view: Arrangement,
    pub live: bool,
    pub choices: Vec<(Command, bool)>,
    file_history: Option<(Command, String)>,
    strict: bool,
    blank: bool,
}
impl Policy {
    pub(super) fn shell(view: Arrangement) -> Self {
        Self {
            view,
            live: true,
            choices: Vec::new(),
            file_history: None,
            strict: false,
            blank: false,
        }
    }

    pub fn new(req: &Request<'_>, ops: &Operations, view: Arrangement) -> Self {
        let blank = req.items.is_empty();
        let folder = crate::command::paste_destination(req.dir, req.items);
        let choices = file_menu::choices(
            blank,
            |cmd| ops.available(cmd, req.items, req.dir),
            |cmd| folder.map(|parent| ops.available(cmd, &[], parent)),
        );
        let mut policy = Self {
            choices,
            view,
            file_history: None,
            live: ops.live(),
            strict: !req.layer,
            blank,
        };
        policy.offer_history(|cmd| ops.history_kind(cmd));
        policy
    }
    pub(super) fn offer_history(&mut self, kind: impl Fn(Command) -> Option<Command>) {
        let available = |action| match action {
            crate::model::LayoutAction::Undo => self.view.undo,
            crate::model::LayoutAction::Redo => self.view.redo,
            _ => false,
        };
        let Some((cmd, change)) =
            file_menu::offer_history(&mut self.choices, self.blank, available, kind)
        else {
            return;
        };
        let noun = match change {
            Change::Rename => "重命名",
            Change::Move => "移动",
            Change::Copy => "复制",
            Change::Shortcut => "粘贴快捷方式",
            Change::Recycle => "移入回收站",
            Change::Paste => "粘贴",
        };
        let shortcut = shortcuts::file_binding(cmd).key;
        let title = if cmd == Command::Undo {
            format!("撤销{noun}(&U)\t{shortcut}")
        } else {
            format!("重做{noun}(&D)\t{shortcut}")
        };
        self.file_history = Some((cmd, title));
    }
    pub fn title(&self, cmd: Command) -> &str {
        match &self.file_history {
            Some((direction, title)) if *direction == cmd => title,
            _ => shortcuts::file_binding(cmd).title,
        }
    }
    pub fn history(&self) -> Option<Command> {
        file_menu::history(&self.choices)
    }
    pub fn replacement_enabled(&self, cmd: Command, source_enabled: bool) -> Option<bool> {
        file_menu::replacement_enabled(&self.choices, cmd, source_enabled)
    }
}

fn bin_selected(req: &Request<'_>, live: bool) -> bool {
    req.layer
        && live
        && !crate::session::isolated()
        && matches!(req.items, [item] if shell::recycle::is_bin(item))
}

pub(super) fn prepare_bin(
    shell: &mut Native,
    req: &Request<'_>,
    ops: &Operations,
    occupied: impl FnOnce() -> Option<bool>,
) -> AppResult<()> {
    if bin_selected(req, ops.live()) {
        shell.empty = catalog::EmptyBin::attach(shell, occupied() == Some(true))?;
    }
    Ok(())
}

// Both native trackers must reject the replaced provider ID, even if
// a menu extension returns it instead of the dedicated confirmation slot.
pub(super) fn resolve_bin(shell: &Native, id: u32) -> AppResult<Option<Choice>> {
    if id == catalog::EMPTY_BIN {
        catalog::EmptyBin::verify(shell)?;
        return Ok(Some(Choice::EmptyBin));
    }
    if shell.empty.as_ref().is_some_and(|bin| bin.source == id) {
        return Err("不允许调用该系统命令".into());
    }
    Ok(None)
}

pub(super) fn verify_empty(
    shell: &Native,
    req: &Request<'_>,
    ops: &Operations,
    occupied: impl FnOnce() -> Option<bool>,
) -> AppResult<()> {
    // Presentation was checked by the respective tracker, while its
    // HMENU still existed. The provider and target must remain valid.
    catalog::EmptyBin::binding(shell)?;
    if !bin_selected(req, ops.live()) || occupied() != Some(true) {
        return Err("清空回收站命令已不可用".into());
    }
    Ok(())
}

fn checked_leaf(menu: HMENU, id: u32) -> AppResult<()> {
    if !layout::root_leaf(menu, id)? {
        return Err("无法确认文件菜单命令".into());
    }
    Ok(())
}

pub(super) struct Session {
    blocked: Vec<u32>,
    redirected: Vec<(u32, Command)>,
    added: Vec<(u32, Command, Box<u8>)>,
}

impl Session {
    pub fn attach(shell: &Native, policy: &Policy, blank: bool) -> AppResult<Self> {
        let root = shell.popup.0;
        let n = unsafe { GetMenuItemCount(Some(root)) };
        if n < 0 {
            return Err("菜单不可用".into());
        }
        let mut result = Self {
            blocked: Vec::new(),
            redirected: Vec::new(),
            added: Vec::new(),
        };
        let mut histories = Vec::new();
        for pos in 0..n as u32 {
            let mut info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_SUBMENU,
                ..Default::default()
            };
            unsafe { GetMenuItemInfoW(root, pos, true, &mut info) }.map_err(error)?;
            if info.fType.contains(MFT_SEPARATOR) || !info.hSubMenu.is_invalid() {
                continue;
            }
            let id = info.wID;
            let Ok(offset) = shell.offset(id) else {
                continue;
            };
            let verb = catalog::canonical(&shell.context, offset);
            let route = file_menu::provider(verb.as_deref(), policy.strict, blank);
            let enable = match route {
                FileVerb::Native => continue,
                FileVerb::GlobalHistory => {
                    // Never reuse the global undo label or its offset.
                    result.blocked.push(id);
                    histories.push((pos, id));
                    continue;
                }
                FileVerb::Blocked => {
                    result.blocked.push(id);
                    false
                }
                FileVerb::Redirect(cmd) => {
                    result.redirected.push((id, cmd));
                    let source_enabled = info.fState.0 & (MFS_DISABLED | MFS_GRAYED).0 == 0;
                    policy
                        .replacement_enabled(cmd, source_enabled)
                        .unwrap_or(false)
                }
            };
            if unsafe { GetMenuItemID(root, pos as i32) } != id {
                return Err("系统菜单已改变".into());
            }
            info.fMask = MIIM_STATE;
            if enable {
                info.fState &= !(MFS_DISABLED | MFS_GRAYED)
            } else {
                // Clearing the state flag alone leaves USER32's default
                // command in place. Never leave a prohibited verb there.
                if route == FileVerb::Blocked && info.fState.contains(MFS_DEFAULT) {
                    unsafe { SetMenuDefaultItem(root, u32::MAX, 0) }.map_err(error)?;
                    info.fState &= !MFS_DEFAULT;
                }
                info.fState |= MFS_GRAYED;
            }
            unsafe { SetMenuItemInfoW(root, pos, true, &info) }.map_err(error)?;
        }
        let history_slot = histories.first().map(|&(pos, _)| pos);
        for (pos, id) in histories.into_iter().rev() {
            if unsafe { GetMenuItemID(root, pos as i32) } != id {
                return Err("系统菜单已改变".into());
            }
            unsafe { RemoveMenu(root, pos, MF_BYPOSITION) }.map_err(error)?;
            if Some(pos) == history_slot && policy.history().is_some() {
                continue;
            }
            // Trim only a plain separator orphaned by this removal. Leave
            // every provider-owned branch and owner-drawn separator alone.
            let count = unsafe { GetMenuItemCount(Some(root)) };
            let i = pos as i32;
            let before = layout::plain_separator(root, i - 1);
            let after = layout::plain_separator(root, i);
            let excess = if after && (i == 0 || before) {
                Some(pos)
            } else if i == count && before {
                Some(pos - 1)
            } else {
                None
            };
            if let Some(extra) = excess {
                unsafe { RemoveMenu(root, extra, MF_BYPOSITION) }.map_err(error)?
            }
        }
        let provided = |cmd| result.redirected.iter().any(|&(_, c)| c == cmd);
        for (index, cmd, _) in file_menu::additions(&policy.choices, false, provided) {
            let id = 0x8300 + index as u32;
            let token = Box::new(0u8);
            let title = HSTRING::from(policy.title(cmd));
            let item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_STRING | MIIM_DATA,
                wID: id,
                dwTypeData: windows::core::PWSTR(title.as_ptr() as _),
                dwItemData: (&*token as *const u8) as usize,
                ..Default::default()
            };
            let at = if matches!(cmd.target(), FileTarget::History(_)) {
                history_slot.unwrap_or(u32::MAX)
            } else {
                u32::MAX
            };
            unsafe { InsertMenuItemW(root, at, true, &item) }.map_err(error)?;
            checked_leaf(root, id)?;
            result.added.push((id, cmd, token));
        }
        Ok(result)
    }

    pub fn id(&self, want: Command) -> Option<u32> {
        self.redirected
            .iter()
            .find_map(|&(id, cmd)| (cmd == want).then_some(id))
            .or_else(|| {
                self.added
                    .iter()
                    .find_map(|(id, cmd, _)| (*cmd == want).then_some(*id))
            })
    }

    pub fn resolve(&self, shell: &Native, id: u32) -> AppResult<Option<Choice>> {
        if let Some(choice) = resolve_bin(shell, id)? {
            return Ok(Some(choice));
        }
        if self.blocked.contains(&id) {
            return Err("不允许调用该系统命令".into());
        }
        let root = shell.popup.0;
        let cmd = if let Some((_, cmd, token)) = self.added.iter().find(|(v, _, _)| *v == id) {
            let mut info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_DATA,
                ..Default::default()
            };
            unsafe { GetMenuItemInfoW(root, id, false, &mut info) }.map_err(error)?;
            if info.dwItemData != (&**token as *const u8) as usize {
                return Err("菜单命令已替换".into());
            }
            *cmd
        } else if let Some(&(_, cmd)) = self.redirected.iter().find(|&&(v, _)| v == id) {
            if catalog::canonical(&shell.context, shell.offset(id)?).as_deref() != Some(cmd.tag()) {
                return Err("文件菜单命令已改变".into());
            }
            cmd
        } else {
            return Ok(None);
        };
        checked_leaf(root, id)?;
        Ok(Some(Choice::Application(Action::File(cmd))))
    }
}

pub(super) fn guard(shell: &Native, offset: u32, policy: &Policy) -> AppResult<()> {
    let verb = catalog::canonical(&shell.context, offset);
    if let Some(layout) = &shell.layout {
        layout.verify_shell(FIRST + offset, verb.as_deref())?;
    }
    if shell
        .empty
        .as_ref()
        .is_some_and(|bin| bin.source == FIRST + offset)
        || file_menu::provider(verb.as_deref(), policy.strict, false) != FileVerb::Native
        || (policy.blank
            && shell.layout.is_none()
            && layout::root_leaf(shell.popup.0, FIRST + offset)?)
    {
        return Err("文件操作必须由桌面确认".into());
    }
    Ok(())
}
