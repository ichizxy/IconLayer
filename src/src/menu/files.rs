//! File verbs are application intents, never raw Shell offsets. Keep the
//! other native commands, including lazy submenu branches, on their provider.
use super::*;
use crate::operations::{Command, Operations};
use Command::*;
use windows::core::HSTRING;

#[cfg(test)]
mod bin_tests;

pub(super) fn command(verb: &str) -> Option<Command> {
    Some(match verb {
        "copy" => Copy,
        "cut" => Cut,
        "paste" => Paste,
        "pastelink" => PasteLink,
        "delete" => Recycle,
        "rename" => Rename,
        "undo" => Undo,
        "redo" => Redo,
        _ => return None,
    })
}

pub(super) fn tag(cmd: Command) -> &'static str {
    match cmd {
        Copy => "copy",
        Cut => "cut",
        Paste => "paste",
        PasteLink => "pastelink",
        Recycle => "delete",
        Permanent => "permanent",
        Rename => "rename",
        Undo => "undo",
        Redo => "redo",
    }
}

pub(super) fn label(cmd: Command) -> &'static str {
    match cmd {
        Copy => "复制(&C)\tCtrl+C",
        Cut => "剪切(&T)\tCtrl+X",
        Paste => "粘贴(&P)\tCtrl+V",
        PasteLink => "粘贴快捷方式(&L)\tCtrl+Alt+V",
        Rename => "重命名(&A)\tF2",
        Recycle => "删除(&D)\tDel",
        Permanent => "永久删除\tShift+Del",
        Undo => "撤销(&U)\tCtrl+Z",
        Redo => "重做(&D)\tCtrl+Y",
    }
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
    pub fn new(req: &Request<'_>, ops: &Operations, view: Arrangement) -> Self {
        let mut choices = Vec::new();
        let blank = req.items.is_empty();
        if !blank {
            for cmd in [Cut, Copy, Recycle, Rename] {
                choices.push((cmd, ops.available(cmd, req.items, req.dir)));
            }
        }
        let folder = match req.items {
            [] => Some(req.dir),
            [i] if i.version.is_some_and(|v| v.is_directory()) => Some(i),
            _ => None,
        };
        if let Some(parent) = folder {
            for cmd in [Paste, PasteLink] {
                choices.push((cmd, ops.available(cmd, &[], parent)));
            }
        }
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
    // The private file history has one direction. Use a single observation
    // for availability and caption; layout takes priority per shortcut.
    pub(super) fn offer_history(&mut self, kind: impl Fn(Command) -> Option<Command>) {
        if !self.blank || self.file_history.is_some() {
            return;
        }
        for (cmd, layout) in [(Undo, self.view.undo), (Redo, self.view.redo)] {
            if layout {
                continue;
            }
            let noun = match kind(cmd) {
                Some(Rename) => "重命名",
                Some(Cut) => "移动",
                Some(Copy) => "复制",
                Some(PasteLink) => "粘贴快捷方式",
                Some(Recycle) => "移入回收站",
                Some(Paste) => "粘贴",
                _ => continue,
            };
            let title = if cmd == Undo {
                format!("撤销{noun}(&U)\tCtrl+Z")
            } else {
                format!("重做{noun}(&D)\tCtrl+Y")
            };
            self.file_history = Some((cmd, title));
            self.choices.push((cmd, true));
            break;
        }
    }
    pub fn title(&self, cmd: Command) -> &str {
        match &self.file_history {
            Some((direction, title)) if *direction == cmd => title,
            _ => label(cmd),
        }
    }
    pub fn history(&self) -> Option<Command> {
        [Undo, Redo].into_iter().find(|&cmd| self.enabled(cmd))
    }
    pub fn replacement_enabled(&self, cmd: Command, source_enabled: bool) -> Option<bool> {
        if matches!(cmd, Undo | Redo) {
            return None;
        }
        let (_, allowed) = self.choices.iter().find(|&&(c, _)| c == cmd)?;
        Some(*allowed && (source_enabled || matches!(cmd, Paste | PasteLink)))
    }
    pub fn enabled(&self, cmd: Command) -> bool {
        self.choices.contains(&(cmd, true))
    }
}

fn bin_selected(req: &Request<'_>, live: bool) -> bool {
    req.layer
        && live
        && !crate::check::isolated()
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

pub(super) fn verify_empty(
    shell: &Native,
    req: &Request<'_>,
    ops: &Operations,
    occupied: impl FnOnce() -> Option<bool>,
) -> AppResult<()> {
    catalog::EmptyBin::verify(shell)?;
    if !bin_selected(req, ops.live()) || occupied() != Some(true) {
        return Err("清空回收站命令已不可用".into());
    }
    Ok(())
}

// A shell history verb targets the global undo stack; it never authorizes
// the application-owned file history, even if displayed text matches.
pub(super) fn prohibited(verb: Option<&str>, strict: bool) -> bool {
    match verb {
        Some("undo" | "redo" | "empty" | "emptyrecyclebin" | "deletepermanently") => true,
        Some("copyaspath") => strict,
        _ => false,
    }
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
            let cmd = verb.as_deref().and_then(command);
            if matches!(cmd, Some(Undo | Redo)) {
                // Never expose another application's undo text or reuse its
                // offset. Only our session token can name a file history.
                result.blocked.push(id);
                histories.push((pos, id));
                continue;
            }
            let unknown = verb.is_none() && blank;
            let denied = unknown || prohibited(verb.as_deref(), policy.strict);
            let enable = if denied {
                result.blocked.push(id);
                false
            } else if let Some(cmd) = cmd {
                result.redirected.push((id, cmd));
                policy
                    .replacement_enabled(cmd, info.fState.0 & (MFS_DISABLED | MFS_GRAYED).0 == 0)
                    .unwrap_or(false)
            } else {
                continue;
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
                if denied && info.fState.contains(MFS_DEFAULT) {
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
        for (index, &(cmd, enabled)) in policy.choices.iter().enumerate() {
            if result.redirected.iter().any(|&(_, c)| c == cmd) || !enabled {
                continue;
            }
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
            let at = if matches!(cmd, Undo | Redo) {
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
        if id == catalog::EMPTY_BIN {
            catalog::EmptyBin::verify(shell)?;
            return Ok(Some(Choice::EmptyBin));
        }
        if self.blocked.contains(&id) || shell.empty.as_ref().is_some_and(|bin| bin.source == id) {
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
            if catalog::canonical(&shell.context, shell.offset(id)?).as_deref() != Some(tag(cmd)) {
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
        || prohibited(verb.as_deref(), policy.strict)
        || verb.as_deref().and_then(command).is_some()
        || (policy.blank
            && shell.layout.is_none()
            && layout::root_leaf(shell.popup.0, FIRST + offset)?)
    {
        return Err("文件操作必须由桌面确认".into());
    }
    Ok(())
}
