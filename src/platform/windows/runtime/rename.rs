use super::*;

pub(super) fn start(window: HWND, cell: &RefCell<State>) {
    let result = (|| -> Result<(), String> {
        let (target, identity, initial) = {
            let state = cell.try_borrow().map_err(|_| "视图正在更新")?;
            if state.app.synthetic {
                return Ok(());
            }
            let selection = input::selection(&state)?;
            if selection.targets.len() != 1 {
                return Err("请仅选择一个真实文件或目录进行重命名".into());
            }
            let target = selection.targets[0].clone();
            let item = state
                .app
                .items
                .iter()
                .find(|i| i.target == target)
                .ok_or("请在选中项目所在视图重命名")?;
            let path = target.file_path().ok_or("系统虚拟项目暂不支持重命名")?;
            let initial = path
                .file_name()
                .ok_or("不能重命名根目录")?
                .to_str()
                .ok_or("名称不是有效 Unicode")?
                .to_owned();
            (target, item.metadata.identity.clone(), initial)
        };
        // Native Unicode edit control supplies IME composition; no application
        // borrow is held while its nested dialog loop dispatches file updates.
        let Some(name) = crate::platform::windows::dialog::text(
            "重命名文件或目录",
            "完整名称（包含扩展名）：",
            &initial,
            255,
        )
        .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };
        crate::domain::filename::validate(&name)?;
        if name == initial {
            return Ok(());
        }
        let state = cell.try_borrow().map_err(|_| "视图正在更新")?;
        if !state.owns_surface(window)
            || !state.shown
            || !state
                .app
                .items
                .iter()
                .any(|i| i.target == target && i.metadata.identity == identity)
        {
            return Err("编辑期间项目或视图已变化，未提交重命名".into());
        }
        state
            .shell
            .as_ref()
            .ok_or("Shell 服务不可用")?
            .rename(target, name)
    })();
    if let Err(error) = result {
        if let Ok(mut state) = cell.try_borrow_mut() {
            state.app.status = error;
            state.redraw();
        }
    }
}
