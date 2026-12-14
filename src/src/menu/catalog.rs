//! Translate one current Shell menu. Visibility is separate from dispatch:
//! labels and persisted keys are never accepted as command identities.
use super::{presenter::Row, *};
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::core::PSTR;
mod bin;
mod native;
mod organization;
mod project;
#[cfg(test)]
mod tests;
mod visibility;
pub(super) use bin::{EMPTY_BIN, EmptyBin};
pub(super) use native::Filter;
pub(super) use visibility::observe_layout;
pub(super) use visibility::scope;
pub(crate) use visibility::{default_entries, history_keys};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShelfAction {
    CreateBox,
    CreateDock,
    Collect,
    Manage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Shelf(ShelfAction),
    CustomizeIcon,
    Settings,
    Refresh,
    ByName,
    ByType,
    Layout(crate::model::LayoutAction),
    New(create::Kind),
    File(crate::operations::Command),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Native { offset: u32, verb: &'static str },
    EmptyBin,
    OpenWith,
    Application(Action),
    System,
    Compatible,
    Switch(Mode),
}

impl Choice {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Native { verb, .. } => verb,
            Self::EmptyBin => "empty",
            Self::OpenWith => "openas",
            Self::Compatible => "compatibility",
            Self::System => "system",
            Self::Switch(mode) => mode.name(),
            Self::Application(action) => match action {
                Action::Shelf(command) => match command {
                    ShelfAction::CreateBox => "shelf-create-box",
                    ShelfAction::CreateDock => "shelf-create-dock",
                    ShelfAction::Collect => "shelf-collect",
                    ShelfAction::Manage => "shelf-manage",
                },
                Action::Settings => "settings",
                Action::CustomizeIcon => "customize-icon",
                Action::Refresh => "refresh",
                Action::ByName => "name",
                Action::ByType => "type",
                Action::Layout(action) => {
                    use crate::model::{IconSize as I, LayoutAction::*, Sort as S};
                    match action {
                        Sort(S::Size) => "size",
                        Sort(S::Modified) => "modified",
                        Sort(S::Name) => "name",
                        Sort(S::Type) => "type",
                        Size(I::Small) => "small",
                        Size(I::Medium) => "medium",
                        Size(I::Large) => "large",
                        Auto => "auto",
                        Grid => "grid",
                        Visible => "visible",
                        Reset => "reset",
                        Undo => "undo",
                        Redo => "redo",
                    }
                }
                Action::New(kind) => kind.name(),
                Action::File(cmd) => files::tag(cmd),
            },
        }
    }
}

pub(super) fn canonical(context: &IContextMenu, offset: u32) -> Option<String> {
    canonical_source(context, offset).map(|(verb, _)| verb)
}

// Remember ANSI-only provenance for matching pre-ANSI presentation
// preferences. Invocation and authorization always use the actual verb.
fn canonical_source(context: &IContextMenu, offset: u32) -> Option<(String, bool)> {
    const CAP: usize = 96;
    let query = |kind, buffer: &mut [u16; CAP]| unsafe {
        (context.vtable().GetCommandString)(
            context.as_raw(),
            offset as usize,
            kind,
            std::ptr::null_mut(),
            PSTR(buffer.as_mut_ptr().cast()),
            CAP as u32,
        )
    };
    // A nonzero sentinel distinguishes an actual terminator from a partial
    // write. Do not reinterpret malformed or contradictory W output as ANSI.
    let mut wide = [u16::MAX; CAP];
    let code = query(GCS_VERBW, &mut wide);
    if code == S_OK && wide[0] != 0 && wide[0] != u16::MAX {
        let end = wide.iter().position(|&u| u == 0)?;
        let verb = String::from_utf16(&wide[..end]).ok()?;
        return (end < CAP - 1 && verb.trim() == verb && !verb.chars().any(char::is_control))
            .then(|| (verb.to_ascii_lowercase(), false));
    }
    if !matches!(code, S_OK | S_FALSE | E_NOTIMPL | E_INVALIDARG | E_FAIL)
        || wide.iter().any(|&u| !matches!(u, 0 | u16::MAX))
    {
        return None;
    }
    // Some older providers implement only GCS_VERBA. Keep a wide-sized,
    // aligned buffer in case a handler ignores the requested encoding.
    let mut ansi = [u16::MAX; CAP];
    if query(GCS_VERBA, &mut ansi) != S_OK {
        return None;
    }
    let bytes = ansi.map(u16::to_ne_bytes);
    let bytes = bytes.as_flattened();
    let end = bytes[..CAP].iter().position(|&b| b == 0)?;
    let token = &bytes[..end];
    if end >= CAP - 1
        || !token.iter().any(u8::is_ascii_alphabetic)
        || !token
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"._-{}".contains(b))
        || bytes[end..].iter().any(|&b| !matches!(b, 0 | u8::MAX))
    {
        return None;
    }
    Some((std::str::from_utf8(token).ok()?.to_ascii_lowercase(), true))
}

pub(super) fn verb(context: &IContextMenu, offset: u32) -> Option<&'static str> {
    known(&canonical(context, offset)?)
}
fn known(verb: &str) -> Option<&'static str> {
    [
        "open",
        "openas",
        "opennewwindow",
        "explore",
        "copy",
        "cut",
        "rename",
        "undo",
        "redo",
        "link",
        "delete",
        "empty",
        "properties",
        "edit",
        "print",
        "paste",
        "pastelink",
        "refresh",
        "view",
        "arrange",
        "groupby",
        "copyaspath",
        "find",
        "runas",
        "opencontaining",
        "openparent",
        "pin",
        "unpin",
        "cmd",
        "powershell",
        "newfolder",
    ]
    .into_iter()
    .find(|v| v.eq_ignore_ascii_case(verb))
}

#[derive(Default)]
pub(super) struct Catalog {
    projection: project::Projection,
    pub rows: Vec<Row>,
    pub choices: Vec<Choice>,
}

fn group(label: &str, icon: &str, children: Vec<Row>) -> Row {
    Row {
        label: label.into(),
        icon: icon.into(),
        enabled: true,
        children,
        ..Default::default()
    }
}

fn separator(rows: &mut Vec<Row>) {
    if rows.last().is_some_and(|r| !r.label.is_empty()) {
        rows.push(Row::default());
    }
}
fn glyph(verb: &str) -> &'static str {
    match verb {
        "open" => "\u{e8a7}",
        "openas" => "\u{e8f1}",
        "copy" => "\u{e8c8}",
        "cut" => "\u{e8c6}",
        "delete" | "empty" => "\u{e74d}",
        "properties" => "\u{e946}",
        "link" => "\u{e71b}",
        "edit" => "\u{e70f}",
        "paste" => "\u{e77f}",
        "refresh" => "\u{e72c}",
        "print" => "\u{e749}",
        "runas" => "\u{ea18}",
        "openparent" | "opencontaining" => "\u{e838}",
        "cmd" | "powershell" => "\u{e756}",
        "copyaspath" => "\u{e8c8}",
        "rename" => "\u{e8ac}",
        "undo" => "\u{e7a7}",
        "redo" => "\u{e7a6}",
        "pin" | "unpin" => "\u{e718}",
        _ => "",
    }
}
fn shortcut(verb: &str) -> &'static str {
    match verb {
        "open" => "Enter",
        "copy" => "Ctrl+C",
        "cut" => "Ctrl+X",
        "delete" => "Del",
        "properties" => "Alt+Enter",
        "paste" => "Ctrl+V",
        "rename" => "F2",
        "pastelink" => "Ctrl+Alt+V",
        "undo" => "Ctrl+Z",
        "redo" => "Ctrl+Y",
        "refresh" => "F5",
        _ => "",
    }
}
impl Catalog {
    fn row(&mut self, label: &str, icon: &str, choice: Choice) -> Row {
        let i = self.choices.len();
        self.choices.push(choice);
        Row {
            label: label.into(),
            icon: icon.into(),
            enabled: true,
            accelerator: match choice {
                Choice::Application(Action::Refresh) => "F5",
                Choice::Application(Action::Layout(_)) => shortcut(choice.tag()),
                Choice::Application(Action::File(cmd)) => shortcut(files::tag(cmd)),
                Choice::Native { verb, .. } => shortcut(verb),
                _ => "",
            },
            command: Some(i),
            ..Default::default()
        }
    }

    fn app(&mut self, label: &str, icon: &str, action: Action) -> Row {
        self.row(label, icon, Choice::Application(action))
    }
    fn new_items(&mut self) -> Row {
        let mut items = vec![self.app("文件夹(&F)", "\u{e8b7}", Action::New(create::Kind::Folder))];
        let texts = create::TEXT
            .into_iter()
            .map(|ext| {
                let label = match ext {
                    "md" => "Markdown",
                    "txt" => "TXT",
                    "csv" => "CSV",
                    "json" => "JSON",
                    "yaml" => "YAML",
                    "xml" => "XML",
                    _ => "LOG",
                };
                self.app(
                    &format!("&{label}"),
                    "\u{e8a5}",
                    Action::New(create::Kind::Text(ext)),
                )
            })
            .collect();
        items.push(group("纯文本(&T)", "\u{e8a5}", texts));
        for (kind, label) in create::office() {
            if items.len() == 2 {
                separator(&mut items)
            }
            items.push(self.app(label, "\u{e8a5}", Action::New(kind)));
        }
        group("快速新建(&W)", "\u{e710}", items)
    }

    pub(super) fn management(&mut self, current: Mode, mut items: Vec<Row>, system: bool) -> Row {
        separator(&mut items);
        let modes = mode::MODES
            .into_iter()
            .map(|(mode, label)| {
                let mut row = self.row(label, "", Choice::Switch(mode));
                row.checked = mode == current;
                row
            })
            .collect();
        let mut selector = group("菜单样式(&M)\tCtrl+Alt+M", "\u{e790}", modes);
        selector.accelerator = "Ctrl+Alt+M";
        items.push(selector);
        items.push(self.app("设置(&S)", "\u{e713}", Action::Settings));
        if system {
            separator(&mut items);
            items.push(self.row("完整原生菜单(&Y)", "\u{e8a9}", Choice::System));
        }
        Row {
            forward_accelerators: true,
            ..group("桌面管理(&M)", "\u{e770}", items)
        }
    }
}

// Ask the Shell about the item, not the extension, then use Windows' own
// Open With dialog. No application is selected by this program.
fn open_with(request: &Request<'_>) -> bool {
    use windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER, SFGAO_LINK};
    let [item] = request.items else { return false };
    if item.version.is_none_or(|v| v.is_directory()) {
        return false;
    }
    let Ok(shell_item) = (unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItem>(
            &windows::core::HSTRING::from(item.source.as_os_str()),
            None,
        )
    }) else {
        return false;
    };
    unsafe { shell_item.GetAttributes(SFGAO_FILESYSTEM | SFGAO_FOLDER | SFGAO_LINK) }
        .is_ok_and(|attrs| attrs == SFGAO_FILESYSTEM)
}

// Keep unprojectable rows in the census. Text is presentation data only;
// a current numeric ID plus its exact Shell path establishes a binding.
#[derive(Clone, Default, PartialEq, Eq)]
struct Entry {
    id: u32,
    data: usize,
    offset: Option<u32>,
    verb: Option<&'static str>,
    raw: Option<String>,
    ansi: bool,
    name: String,
    child: HMENU,
    bitmap: HBITMAP,
    special: bool,
    separator: bool,
    enabled: bool,
    checked: bool,
    default_item: bool,
}

impl Entry {
    fn read(menu: HMENU, pos: u32, count: u32) -> AppResult<Self> {
        let mut label = [0u16; 1024];
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE
                | MIIM_STRING
                | MIIM_ID
                | MIIM_SUBMENU
                | MIIM_STATE
                | MIIM_DATA
                | MIIM_BITMAP,
            cch: label.len() as u32,
            dwTypeData: windows::core::PWSTR(label.as_mut_ptr()),
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(menu, pos, true, &mut info) }.map_err(error)?;
        let separator = info.fType.contains(MFT_SEPARATOR);
        let offset = info
            .wID
            .checked_sub(FIRST)
            .filter(|i| !separator && *i < count);
        let bitmap = info.hbmpItem.0 as usize;
        let truncated = info.cch as usize >= label.len() - 1;
        let special = truncated
            || bitmap == HBMMENU_CALLBACK.0 as usize
            || info.fType.contains(MFT_OWNERDRAW);
        Ok(Entry {
            id: info.wID,
            data: info.dwItemData,
            offset,
            name: if truncated {
                String::new()
            } else {
                String::from_utf16_lossy(&label[..info.cch as usize])
            },
            child: info.hSubMenu,
            // GDI handles may be sign-extended on 64-bit systems. Compare
            // the reserved sentinels as pointer values, never signed IDs.
            bitmap: if bitmap > HBMMENU_POPUP_MINIMIZE.0 as usize
                && bitmap != HBMMENU_CALLBACK.0 as usize
            {
                info.hbmpItem
            } else {
                HBITMAP::default()
            },
            special,
            separator,
            enabled: info.fState.0 & (MFS_GRAYED | MFS_DISABLED).0 == 0,
            checked: info.fState.contains(MFS_CHECKED),
            default_item: info.fState.contains(MFS_DEFAULT),
            ..Default::default()
        })
    }

    fn identify(&mut self, context: &IContextMenu) {
        let (raw, ansi) = self
            .offset
            .and_then(|i| canonical_source(context, i))
            .unzip();
        self.raw = raw;
        self.ansi = ansi.unwrap_or(false);
        self.verb = self.raw.as_deref().and_then(known);
    }
}

fn level(menu: HMENU, context: &IContextMenu, count: u32) -> AppResult<Vec<Entry>> {
    let n = unsafe { GetMenuItemCount(Some(menu)) };
    if !(0..=4096).contains(&n) {
        return Err("系统菜单大小异常".into());
    }
    let mut rows = (0..n as u32)
        .map(|pos| Entry::read(menu, pos, count))
        .collect::<AppResult<Vec<_>>>()?;
    for row in &mut rows {
        row.identify(context);
    }
    if unsafe { GetMenuItemCount(Some(menu)) } != n {
        return Err("系统菜单已改变".into());
    }
    Ok(rows)
}

fn entries(shell: &Native) -> AppResult<Vec<Entry>> {
    level(shell.popup.0, &shell.context, shell.count)
}
fn unique(entries: &[Entry], pos: usize) -> Option<(u32, &'static str)> {
    let candidate = &entries[pos];
    let offset = candidate.offset?;
    let verb = candidate.verb?;
    if candidate.special
        || !candidate.child.is_invalid()
        || candidate.name.is_empty()
        || entries.iter().enumerate().any(|(i, e)| {
            i != pos && (e.offset == Some(offset) || (verb != "open" && e.verb == Some(verb)))
        })
    {
        return None;
    }
    Some((offset, verb))
}

pub(super) fn verify(shell: &Native, offset: u32, verb: &str) -> AppResult<()> {
    let now = entries(shell)?;
    let valid = now
        .iter()
        .enumerate()
        .any(|(pos, item)| item.enabled && unique(&now, pos) == Some((offset, verb)));
    if !valid || verb == "open" && !shell.default_open(offset) {
        return Err("系统菜单命令不可用或无法唯一识别".into());
    }
    Ok(())
}

#[test]
fn ambiguous_commands_are_not_proxied() {
    for verb in ["copy", "cut", "delete", "properties", "openas", "refresh"] {
        let mut list = [
            Entry {
                offset: Some(1),
                verb: Some(verb),
                name: "first".into(),
                enabled: true,
                ..Default::default()
            },
            Entry::default(),
        ];
        assert_eq!(unique(&list, 0), Some((1, verb)));
        list[1] = Entry {
            offset: Some(2),
            verb: Some(verb),
            ..Default::default()
        };
        assert!(unique(&list, 0).is_none()); // even when the duplicate is owner-drawn or disabled
        list[1].name = "other".into();
        assert!(unique(&list, 1).is_none());
        list[1].offset = Some(1);
        list[1].verb = Some("open");
        assert!(unique(&list, 0).is_none() && unique(&list, 1).is_none());
    }
}

pub(super) fn property_offset(shell: &Native) -> AppResult<u32> {
    let rows = entries(shell)?;
    rows.iter()
        .enumerate()
        .find_map(|(i, row)| {
            let (offset, verb) = unique(&rows, i)?;
            (row.enabled && verb == "properties").then_some(offset)
        })
        .ok_or_else(|| "当前项目没有可用的属性命令".into())
}

pub(super) fn census(shell: &Native, req: &Request<'_>) -> AppResult<()> {
    if !crate::check::isolated()
        || !std::env::args_os().nth(1).is_some_and(|s| {
            s == "--check-menu-modes"
                || s == "--check-menu-integration"
                || s == crate::check::menus::process::FILES
        })
    {
        return Ok(());
    }
    let root = shell.popup.0;
    let n = unsafe { GetMenuItemCount(Some(root)) };
    let (mut leaves, mut subs, mut missing, mut enabled, mut sensitive, mut undo) =
        (0, 0, 0, 0, 0, 0);
    for pos in 0..n as u32 {
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_SUBMENU,
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(root, pos, true, &mut info) }.map_err(error)?;
        if info.fType.contains(MFT_SEPARATOR) {
            continue;
        }
        if !info.hSubMenu.is_invalid() {
            subs += 1;
            continue;
        }
        let Ok(offset) = shell.offset(info.wID) else {
            continue;
        };
        leaves += 1;
        match canonical(&shell.context, offset).as_deref() {
            None => {
                missing += 1;
                if info.fState.0 & (MFS_GRAYED | MFS_DISABLED).0 == 0 {
                    enabled += 1
                }
            }
            Some("copy" | "cut" | "rename" | "paste" | "pastelink" | "delete") => sensitive += 1,
            Some("undo" | "redo") => undo += 1,
            _ => {}
        }
    }
    let kind = match req.items {
        [] => "background",
        [x] if x.version.is_none() => "virtual",
        [x] if x.version.is_some_and(|v| v.is_directory()) => "folder",
        [_] => "single",
        _ => "multi",
    };
    println!(
        r#"{{"menu_census":"{kind}","root_leaves":{leaves},"submenus":{subs},"missing_verb":{missing},"enabled_unidentified":{enabled},"controlled":{sensitive},"history":{undo}}}"#
    );
    Ok(())
}
