use super::*;
pub(super) mod checks;
use crate::application::{
    background_job::BackgroundJob,
    themes::{ThemeCompletion, ThemeRequest},
};
pub(super) const READY: u32 = WM_APP + 21;
pub(super) struct Transfer {
    job: BackgroundJob<ThemeCompletion>,
    revision: u64,
}
fn buttons(editor: &Editor, window: HWND, busy: bool) {
    unsafe {
        EnableWindow(GetDlgItem(window, IDOK), (!busy) as i32);
        for id in [appearance::IMPORT, appearance::EXPORT] {
            EnableWindow(
                GetDlgItem(window, id as i32),
                (!busy && editor.theme_service.is_some()) as i32,
            );
        }
    }
}
pub(super) fn choose(editor: &Editor, window: HWND, export: bool) -> AppResult<()> {
    if editor.theme_service.is_none() {
        return Err("界面预览不读写主题文件".into());
    }
    if editor.transfer.borrow().is_some() {
        return Err("主题任务尚未完成".into());
    }
    let style = if export {
        Some(
            editor
                .appearance
                .borrow()
                .as_ref()
                .ok_or("外观控件未就绪")?
                .current()?,
        )
    } else {
        None
    };
    let Some(path) = super::super::theme_files::choose(window, export)? else {
        return Ok(());
    };
    if editor.done.get() {
        return Ok(());
    }
    let request = if let Some(appearance) = style {
        ThemeRequest::Export {
            directory: path,
            appearance,
        }
    } else {
        ThemeRequest::Import(path)
    };
    start(editor, window, request)
}
pub(super) fn start(editor: &Editor, window: HWND, request: ThemeRequest) -> AppResult<()> {
    if editor.transfer.borrow().is_some() {
        return Err("主题任务尚未完成".into());
    }
    let service = editor.theme_service.as_ref().ok_or("主题文件服务未接入")?;
    let revision = editor
        .appearance
        .borrow()
        .as_ref()
        .ok_or("外观编辑未就绪")?
        .revision();
    let target = window as usize;
    let job = service.start(request, move || unsafe {
        PostMessageW(target as HWND, READY, 0, 0);
    })?;
    *editor.transfer.borrow_mut() = Some(Transfer { job, revision });
    buttons(editor, window, true);
    editor.show_error("正在处理主题文件…");
    Ok(())
}
pub(super) fn completed(editor: &Editor, window: HWND) {
    let result = {
        let held = editor.transfer.borrow();
        held.as_ref().and_then(|transfer| {
            transfer
                .job
                .take_result()
                .map(|result| (transfer.revision, result))
        })
    };
    let Some((revision, result)) = result else {
        return;
    };
    editor.transfer.borrow_mut().take();
    buttons(editor, window, false);
    let message = match result {
        Ok(ThemeCompletion::Imported(style)) => editor
            .appearance
            .borrow()
            .as_ref()
            .ok_or("外观控件未就绪")
            .and_then(|view| {
                view.imported(style, revision)
                    .map_err(|_| "导入期间外观已编辑或切换，请重新导入；当前草稿已保留")
            })
            .map(|_| "主题已载入草稿，保存后应用。".to_string())
            .unwrap_or_else(str::to_string),
        Ok(ThemeCompletion::Exported(path)) => format!("已导出当前外观：{}", path.display()),
        Err(error) => format!("主题文件处理失败：{error}"),
    };
    editor.show_error(&message);
}
