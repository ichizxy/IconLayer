//! Menu-only evidence for the two locally owned IMenus. The catalog here
//! labels observations; it is never used to select or invoke a command.
use super::*;
pub(super) mod owner;
mod shape;

pub(super) fn popup_handle(w: HWND) -> Option<HMENU> {
    shape::handle(w)
}

pub(super) fn token(text: &str) -> &'static str {
    let clean = text.replace('&', "");
    let mut s = clean.trim();
    if let Some((head, key)) = s.rsplit_once('(')
        && let Some(key) = key.strip_suffix(')')
        && key.len() == 1
        && key.as_bytes()[0].is_ascii_alphabetic()
    {
        s = head.trim_end();
    }
    match s {
        "新建" | "New" => "new",
        "Office 文档" => "office",
        "纯文本" | "Plain text" => "plain_text",
        "显示与排列" => "display_sort",
        "查看" | "View" => "view",
        "排序方式" | "Sort by" => "sort",
        "排列方式" | "Arrange by" => "arrange",
        "分组依据" | "Group by" => "group",
        "刷新" | "Refresh" => "refresh",
        "在此处打开命令窗口" => "cmd",
        "搜索 Everything..." | "搜索 Everything…" => "everything",
        "授予访问权限" => "access",
        "Paste Into File" => "paste_into",
        "打开" | "Open" => "open",
        "打开方式" | "Open with" => "open_with",
        "编辑" | "Edit" => "edit",
        "复制绝对路径" => "absolute_path",
        "7-Zip" => "seven_zip",
        "发送到" | "Send to" => "send_to",
        "剪切" | "Cut" => "cut",
        "复制" | "Copy" => "copy",
        "粘贴" | "Paste" => "paste",
        "粘贴快捷方式" => "paste_link",
        "创建快捷方式" => "shortcut",
        "重命名" | "Rename" => "rename",
        "删除" | "Delete" => "delete",
        "属性" | "Properties" => "properties",
        "文件夹" | "Folder" => "folder",
        "Microsoft Word 文档" => "word",
        "Word" => "word",
        "PowerPoint" => "powerpoint",
        "Excel" => "excel",
        "Microsoft PowerPoint 演示文稿" => "powerpoint",
        "Microsoft Excel 工作表" => "excel",
        "Markdown Document" => "markdown_document",
        "文本文档" | "Text Document" => "text_document",
        "TXT" | "CSV" | "JSON" | "YAML" | "XML" | "LOG" | "Markdown" => "text_format",
        _ => "other",
    }
}

#[derive(PartialEq, Eq)]
struct RowInfo {
    label: &'static str,
    submenu: bool,
    owner_draw: bool,
    disabled: bool,
}

fn item(menu: HMENU, pos: i32) -> AppResult<RowInfo> {
    let mut text = [0u16; 128];
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE | MIIM_STRING | MIIM_SUBMENU | MIIM_STATE,
        cch: text.len() as u32,
        dwTypeData: windows::core::PWSTR(text.as_mut_ptr()),
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, pos as u32, true, &mut info) }.map_err(error)?;
    let label = if info.fType.contains(MFT_SEPARATOR) {
        "separator"
    } else if info.cch >= 127 {
        "other"
    } else {
        token(&String::from_utf16_lossy(&text[..info.cch as usize]))
    };
    Ok(RowInfo {
        label,
        submenu: !info.hSubMenu.is_invalid(),
        owner_draw: info.fType.contains(MFT_OWNERDRAW),
        disabled: info.fState.0 & (MFS_GRAYED | MFS_DISABLED).0 != 0,
    })
}

pub(super) fn new_position(menu: HMENU, count: i32) -> AppResult<u32> {
    let mut found = None;
    for i in 0..count {
        let row = item(menu, i)?;
        if row.label == "new" && row.submenu && !row.disabled && found.replace(i as u32).is_some() {
            return Err("多个新建子菜单，停止导航".into());
        }
    }
    found.ok_or_else(|| "没有可确认的新建子菜单".into())
}

// Identify decorations only in the menu we supplied, using the actual
// attached handles. Never carry those positions over to a replacement.
fn body(test: Option<&Test>, menu: HMENU, count: i32) -> AppResult<(std::ops::Range<i32>, i32)> {
    let Some(test) = test else {
        return Ok((0..count, 0));
    };
    let modes = test.selector.get();
    let group = unsafe { GetSubMenu(menu, count - 1) };
    let size = crate::menu::mode::MODES.len() as i32;
    if test.root.get() != menu
        || count < 1
        || modes.is_invalid()
        || group.is_invalid()
        || !(0..unsafe { GetMenuItemCount(Some(group)) })
            .any(|i| unsafe { GetSubMenu(group, i) } == modes)
        || unsafe { GetMenuItemCount(Some(modes)) } != size
        || (0..size).any(|i| {
            Mode::from_id(unsafe { GetMenuItemID(modes, i) })
                != Some(crate::menu::mode::MODES[i as usize].0)
        })
    {
        return Err("无法识别桌面管理和菜单样式".into());
    }
    let arrange = test.arrange.get();
    if !arrange.is_invalid() && unsafe { GetSubMenu(group, 0) } != arrange {
        return Err("无法识别应用排列".into());
    }
    let end = count - 1 - i32::from(count > 1 && item(menu, count - 2)?.label == "separator");
    Ok((0..end, test.shared.get()))
}

#[test]
fn unrecognized_labels_are_never_saved() {
    assert_eq!(token("排列方式(&A)"), "arrange");
    assert_eq!(token("Sort by"), "sort");
    assert_eq!(token("新建(&W)"), "new");
    assert_eq!(token("新建(&W)\tX:/secret"), "other");
    assert_eq!(token("打开 recent-file"), "other");
}
