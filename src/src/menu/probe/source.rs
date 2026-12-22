//! Query only. Positions, labels and offsets describe this instance;
//! none is a dispatch token. Never emit unrecognized Shell strings.
use super::*;
use windows::core::{PSTR, PWSTR};

fn names(context: &IContextMenu, offset: u32) -> (i32, &'static str) {
    let mut text = [0u16; 128];
    let code = unsafe {
        (context.vtable().GetCommandString)(
            context.as_raw(),
            offset as usize,
            GCS_VERBW,
            std::ptr::null_mut(),
            PSTR(text.as_mut_ptr().cast()),
            text.len() as u32,
        )
    };
    let Some(end) = text.iter().position(|&u| u == 0).filter(|_| code == S_OK) else {
        return (code.0, "none");
    };
    let name = String::from_utf16_lossy(&text[..end]);
    let verb = [
        "view",
        "sort",
        "arrange",
        "group",
        "sortby",
        "groupby",
        "sortbyname",
        "sortbytype",
        "name",
        "type",
        "new",
        "refresh",
        "paste",
        "pastelink",
        "properties",
        "cmd",
        "powershell",
        "open",
        "viewmode",
        "sortascending",
        "sortdescending",
        "ascending",
        "descending",
        "system.itemnamedisplay",
        "system.itemtypetext",
    ]
    .into_iter()
    .find(|x| x.eq_ignore_ascii_case(&name))
    .unwrap_or("other");
    (code.0, verb)
}

fn describe(source: &str, shell: &Native, menu: HMENU, parent: i32) -> AppResult<()> {
    let n = unsafe { GetMenuItemCount(Some(menu)) };
    if !(0..=512).contains(&n) {
        return Err("菜单行数异常".into());
    }
    for pos in 0..n {
        let mut title = [0u16; 256];
        let mut item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_SUBMENU | MIIM_ID | MIIM_STRING | MIIM_STATE,
            dwTypeData: PWSTR(title.as_mut_ptr()),
            cch: title.len() as u32,
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(menu, pos as u32, true, &mut item) }.map_err(error)?;
        if item.fType.contains(MFT_SEPARATOR) {
            continue;
        }
        let child = !item.hSubMenu.is_invalid();
        let label = if item.cch < 255 && !item.fType.contains(MFT_OWNERDRAW) {
            label(&String::from_utf16_lossy(&title[..item.cch as usize]))
        } else {
            "other"
        };
        let (offset, code, verb) = if let Ok(id) = shell.offset(item.wID) {
            let (code, verb) = names(&shell.context, id);
            (id as i32, format!("0x{code:08x}"), verb)
        } else {
            (-1, "not_queried".to_string(), "none")
        };
        let enabled = item.fState.0 & (MFS_DISABLED | MFS_GRAYED).0 == 0;
        println!(
            r#"{{"source":"{source}","parent":{parent},"row":{pos},"label":"{label}","submenu":{child},"offset":{offset},"hr":"{code}","verb":"{verb}","enabled":{enabled}}}"#
        );
        if parent < 0 && child {
            describe(source, shell, item.hSubMenu, pos)?;
        }
    }
    Ok(())
}

pub(crate) fn compare(req: &Request<'_>) -> AppResult<()> {
    if !crate::session::isolated() || req.layer || !req.items.is_empty() {
        return Err("需隔离空白来源".into());
    }
    let bound = Native::query(req, shell::context(&[], Some(&req.dir.source), req.owner)?)?;
    describe("folder", &bound, bound.popup.0, -1)?;
    drop(bound);
    let preview = shell::view::Preview::default();
    let mut first = None;
    for pass in 1..=2 {
        let begin = Instant::now();
        let (host, bg) = preview.background(req.owner, req.dir)?;
        let took = begin.elapsed().as_micros();
        let child = bg.hwnd;
        if *first.get_or_insert((host, child)) != (host, child)
            || unsafe { GetFocus() } != req.owner
        {
            return Err("视图或焦点改变".into());
        }
        let shell = Native::query(req, bg.menu)?;
        let total = begin.elapsed().as_micros();
        let c = bg.columns;
        println!(
            r#"{{"source":"view","pass":{pass},"acquire_us":{took},"with_query_us":{total},"name":{},"type":{},"sort":"{}","host":{},"view":{}}}"#,
            c.name, c.kind, c.applied, host.0 as usize, child.0 as usize
        );
        describe("view", &shell, shell.popup.0, -1)?;
    }
    preview.close();
    if let Some((host, view)) = first
        && unsafe { IsWindow(Some(host)).as_bool() || IsWindow(Some(view)).as_bool() }
    {
        return Err("视图未释放".into());
    }
    Ok(())
}
