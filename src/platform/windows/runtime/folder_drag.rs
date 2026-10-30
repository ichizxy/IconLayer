//! OLE owns the nested loop; no State/Manager borrow survives into it.
use super::*;
pub(super) fn start(cell: &RefCell<State>, id: u64) {
    let (port, weak, lease) = {
        let Ok(state) = cell.try_borrow() else {
            return;
        };
        let Some(port) = state.workspace.clone() else {
            return;
        };
        let Some(registration) = &state.drop_registration else {
            return;
        };
        (port, state.weak.clone(), registration.lease())
    };
    port.finish_selection();
    let result = (|| {
        let (_scope, object, ticket) = port.begin_folder_drag(id)?;
        ole::drag_folder(object, move || {
            lease.valid()
                && port.folder_source_alive(ticket)
                && weak.upgrade().is_some_and(|cell| {
                    cell.try_borrow()
                        .is_ok_and(|s| s.shown && s.owns_surface(s.front))
                })
        })
    })();
    if let Ok(mut state) = cell.try_borrow_mut() {
        if state.owns_surface(state.front) {
            state.app.status = result.unwrap_or_else(|e| format!("文件夹整理未完成：{e}"));
            state.redraw();
        }
    }
}
