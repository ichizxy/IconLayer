//! Isolated comparisons, each with one pinned pair and one preview. Change
//! only the menu source, the owner, or the site on a fresh menu object.
use super::{view_host::Host, *};
use crate::{
    menu::{Mode, Request, probe},
    model::Mods,
    ole::Host as _,
    shell,
    snapshot::Bound,
};
use windows::Win32::{
    Graphics::Gdi::ClientToScreen,
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{GetCapture, GetFocus, SetFocus},
        Shell::{IShellItemArray, SHCreateShellItemArrayFromDataObject},
    },
};

mod owners;
pub(super) use owners::extension_pair;
mod pair;
mod rows;
mod services;
use pair::{Pair, Study};
use rows::Query;

fn local(hwnd: HWND) -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid)) == GetCurrentThreadId()
            && pid == GetCurrentProcessId()
    }
}

fn check_model(p: &Probe<'_>, pair: &Pair, ids: &[usize]) -> AppResult<()> {
    p.no_error()?;
    pair.verify()?;
    let owner = p.window.hwnd;
    verify!(unsafe { IsWindowVisible(owner) }.as_bool());
    verify!(local(owner) && p.window.state.can_commit());
    verify!(unsafe { GetFocus() } == owner && unsafe { GetCapture() }.is_invalid());
    verify!(p.window.theme() == Mode::Native && p.selected() == ids);
    let state = p.window.state.borrow();
    verify!(!state.single_click && state.desktop.selection().eq(ids.iter().copied()));
    verify!(
        state
            .items()
            .iter()
            .map(|item| Path::new(&item.source))
            .eq(pair.paths.iter().map(|p| p.as_path()))
    );
    Ok(())
}

fn check_view(p: &Probe<'_>, pair: &Pair, view: &Host, ids: &[usize]) -> AppResult<()> {
    check_model(p, pair, ids)?;
    verify!(local(view.hwnd()) && unsafe { IsChild(p.window.hwnd, view.hwnd()) }.as_bool());
    view.verify(ids)?;
    check_model(p, pair, ids)
}

// A separate readback through the same underlying PIDL binding.
// This is a local IDataObject, not the clipboard or an extension's state.
fn check_pidls(
    view: &Host,
    owner: HWND,
    names: &[std::ffi::OsString],
    ids: &[usize],
    phase: &str,
) -> AppResult<()> {
    let data = shell::data_object(names, owner).map_err(|_| "PIDL 数据对象绑定失败")?;
    let array: IShellItemArray = unsafe { SHCreateShellItemArrayFromDataObject(&data) }
        .map_err(|_| "PIDL 选区不能回读为 Shell 对象")?;
    view.check_array(&array, ids)?;
    println!(r#"{{"phase":"{phase}","separate_pidl_data_object":{ids:?}}}"#);
    Ok(())
}

fn compare(
    p: &Probe<'_>,
    pair: &Pair,
    host: Option<&Host>,
    phase: &str,
    ids: &[usize],
) -> AppResult<Query> {
    let owner = p.window.hwnd;
    let validate = || match host {
        Some(view) => check_view(p, pair, view, ids),
        None => check_model(p, pair, ids),
    };
    let items: Vec<_> = ids.iter().map(|&i| pair.files[i].clone()).collect();
    let names: Vec<_> = items.iter().map(|b| b.source.clone()).collect();
    if let Some(view) = host
        && !ids.is_empty()
    {
        validate()?;
        check_pidls(view, owner, &names, ids, phase)?;
    }
    let mut at = POINT { x: 24, y: 24 };
    unsafe { ClientToScreen(owner, &mut at) }
        .ok()
        .map_err(shell::error)?;
    let req = Request {
        owner,
        items: &items,
        dir: &pair.dir,
        layer: false,
        at,
        keys: Mods::default(),
        mode: Mode::Native,
    };
    let observe = |case: &str, from: Option<&Host>| -> AppResult<Query> {
        let source = match (from.is_some(), ids.is_empty()) {
            (false, true) => "IShellFolder.CreateViewObject",
            (false, false) => "shell.context.selected_PIDLs",
            (true, true) => "IShellView.SVGIO_BACKGROUND",
            (true, false) => "IShellView.SVGIO_SELECTION",
        };
        println!(
            r#"{{"case":"{case}","source":"{source}","owner":{},"view":{},"model":{ids:?},"requested":"native"}}"#,
            owner.0 as usize,
            host.map_or(0, |v| v.hwnd().0 as usize)
        );
        validate()?;
        let context = match from {
            Some(view) => view.context(ids)?,
            None => shell::context(&names, Some(pair.root.as_os_str()), owner)
                .map_err(|_| "原始 Shell 文件夹路由绑定失败")?,
        };
        let mut query = None;
        probe::view_popup(&req, context, p.dir, case, &validate, |menu, span, ctx| {
            query = Some(Query::read(case, menu, span, ctx)?);
            Ok(())
        })?;
        validate()?;
        println!(
            r#"{{"case":"{case}","provider":"system_classic","result":"cancelled","commands":0,"model_after":{ids:?},"focus":"owner","capture":false}}"#
        );
        query.ok_or_else(|| "缺少初始菜单回执".into())
    };
    let left = format!("folder-{phase}");
    let original = observe(&left, None)?;
    if let Some(view) = host {
        let right = format!("view-{phase}");
        let hosted = observe(&right, Some(view))?;
        original.compare(&hosted, &left, &right);
    }
    Ok(original)
}

/// Apply the same identity and stale-selection checks to all studies.
/// All synthetic model input goes only to the outer preview's one-shot gate.
fn drive(
    pair: &Pair,
    p: Probe<'_>,
    host: Host,
    mut visit: impl FnMut(&Probe<'_>, &Host, &str, &[usize]) -> AppResult<()>,
) -> AppResult<()> {
    let owner = p.window.hwnd;
    let view = host.hwnd();
    verify!(local(owner) && local(view) && unsafe { IsChild(owner, view) }.as_bool());
    unsafe {
        let _ = SetFocus(Some(owner));
    }
    check_model(&p, pair, &[])?;
    for (phase, input, expected) in [
        ("background", None, &[][..]),
        ("alpha", Some((0, 0)), &[0]),
        ("both", Some((1, 8)), &[0, 1]),
        ("beta", Some((0, 8)), &[1]),
        ("clear", None, &[]),
    ] {
        if let Some((id, flags)) = input {
            p.click(id, flags);
        } else {
            p.send(WM_KEYDOWN, VK_ESCAPE.0 as usize, 0);
        }
        check_model(&p, pair, expected)?;
        let ids = p.selected();
        println!(r#"{{"phase":"{phase}","sync_from_model":{ids:?}}}"#);
        host.sync(&ids)?;
        // Equal cardinality is not identity. A stale request must not even
        // reach the menu query, including after clearing the selection.
        if phase == "beta" || phase == "clear" {
            let stale = if phase == "beta" { [0] } else { [1] };
            verify!(host.context(&stale).is_err());
            println!(r#"{{"phase":"{phase}","stale_rejected":{stale:?}}}"#);
        }
        visit(&p, &host, phase, &ids)?;
    }
    host.close()?;
    verify!(!unsafe { IsWindow(Some(view)) }.as_bool());
    check_model(&p, pair, &[])?;
    drop(p);
    verify!(!unsafe { IsWindow(Some(owner)) }.as_bool());
    pair.verify()
}

pub(super) fn measure_interfaces() -> AppResult<()> {
    verify!(crate::session::isolated());
    let pair = Pair::new(Study::Source)?;
    let p = pair.preview()?;
    let host = Host::new(p.window.hwnd, &pair.root, &pair.paths)?;
    host.settle()?;
    drive(&pair, p, host, |p, host, _, ids| {
        check_view(p, &pair, host, ids)?;
        host.measure_interfaces(ids)?;
        check_view(p, &pair, host, ids)
    })
}

fn survey() -> AppResult<()> {
    verify!(crate::session::isolated());
    let pair = Pair::new(Study::Source)?;
    let p = pair.preview()?;
    let before = compare(&p, &pair, None, "unmounted", &[])?;
    let host = Host::new(p.window.hwnd, &pair.root, &pair.paths)?;
    drive(&pair, p, host, |p, host, phase, ids| {
        let folder = compare(p, &pair, Some(host), phase, ids)?;
        if phase == "background" {
            before.compare(&folder, "folder-unmounted", "folder-background");
        }
        Ok(())
    })?;
    println!(
        r#"{{"scope":"folder_vs_active_view","popups":11,"commands":0,"fixture":"same_members_ids_and_bytes","view_and_owner":"destroyed","pixel_capture":false}}"#
    );
    Ok(())
}

pub fn run() -> AppResult<()> {
    survey().inspect_err(|_| {
        println!(r#"{{"scope":"folder_vs_active_view","status":"incomplete","commands":0}}"#);
    })
}

pub fn owners() -> AppResult<()> {
    owners::survey().inspect_err(|_| {
        println!(r#"{{"scope":"active_view_owner","status":"incomplete","commands":0}}"#);
    })
}

pub fn services() -> AppResult<()> {
    services::survey()
}
