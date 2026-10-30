//! Replies only to this test process's owned confirmation, never another app.
use super::*;
use std::time::{Duration, Instant};

unsafe extern "system" fn find(window: HWND, data: LPARAM) -> i32 {
    unsafe {
        let request = &mut *(data as *mut (usize, usize));
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        let mut name = [0u16; 40];
        let size = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32);
        if process == std::process::id()
            && GetWindow(window, GW_OWNER) as usize == request.0
            && String::from_utf16_lossy(&name[..size.max(0) as usize]) == "#32770"
        {
            request.1 = window as usize;
            return 0;
        }
        1
    }
}

fn respond(owner: usize, answer: i32) -> AppResult<bool> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let mut found = (owner, 0);
        unsafe { EnumWindows(Some(find), &mut found as *mut _ as LPARAM) };
        if found.1 != 0 {
            let window = found.1 as HWND;
            let no = unsafe { GetDlgItem(window, IDNO) };
            let yes = unsafe { GetDlgItem(window, IDYES) };
            // Low four button style bits identify the default push button.
            let default_no = !no.is_null()
                && !yes.is_null()
                && unsafe { GetWindowLongPtrW(no, GWL_STYLE) as u32 & 0xf == 1 };
            unsafe { PostMessageW(window, WM_COMMAND, answer as usize, 0) };
            return Ok(default_no);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("未找到本次测试的解散确认对话框".into())
}

pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let saved = cell.borrow().model.clone();
    let owner = cell.borrow().controller as usize;
    let id = cell
        .borrow()
        .model
        .config()
        .groups
        .iter()
        .find(|g| {
            matches!(g.kind, GroupKind::Classification)
                && cell
                    .borrow()
                    .model
                    .config()
                    .presentation
                    .get(&g.id)
                    .is_none_or(|p| p.desktop.is_none())
        })
        .map(|g| g.id)
        .ok_or("需要普通分类盒子")?;
    let before = serde_json::to_value(saved.config())?;
    let result = (|| -> AppResult<()> {
        for answer in [IDNO, IDYES] {
            let reply =
                std::thread::spawn(move || respond(owner, answer).map_err(|e| e.to_string()));
            cell.borrow().port.send(Action::Remove(id));
            commands::drain(cell);
            let default_no = reply.join().map_err(|_| "确认检查线程异常")??;
            if !default_no {
                return Err("解散确认缺少是/否按钮或默认值不是否".into());
            }
            let current = cell.borrow();
            if answer == IDNO && serde_json::to_value(current.model.config())? != before {
                return Err("取消解散更改了配置".into());
            }
            if answer == IDYES && current.model.config().groups.iter().any(|g| g.id == id) {
                return Err("确认解散没有移除盒子".into());
            }
        }
        Ok(())
    })();
    let mut manager = cell.borrow_mut();
    manager.port.queue.borrow_mut().clear();
    manager.model = saved;
    manager.history.clear();
    manager.sync_boxes(true)?;
    manager.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"native_dissolve_confirmation":"passed",
        "default_no":true,"cancel_preserves_config":true,"confirm_dissolves":true,
        "input_scope":"own test process confirmation only","human_mouse_click":"not tested"})
    );
    Ok(())
}
