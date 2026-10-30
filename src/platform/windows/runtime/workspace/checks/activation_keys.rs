use super::*;
use crate::application::{
    ports::{IconImage, ShellAccess},
    shell_worker::ShellWorker,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

static MENU_SEEN: AtomicBool = AtomicBool::new(false);
unsafe extern "system" fn dismiss_menu(window: HWND, _: u32, timer: usize, _: u32) {
    unsafe {
        KillTimer(window, timer);
        let mut info: GUITHREADINFO = zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
            &mut info,
        ) != 0
            && info.flags & (GUI_POPUPMENUMODE | GUI_INMENUMODE) != 0
        {
            MENU_SEEN.store(true, Ordering::Relaxed);
        }
        EndMenu();
    }
}

struct RecordingShell(mpsc::Sender<ItemTarget>);
impl ShellAccess for RecordingShell {
    fn icon(&mut self, _: &ItemTarget, _: u32) -> AppResult<IconImage> {
        Err("keyboard probe does not load icons".into())
    }
    fn open(&mut self, target: &ItemTarget) -> AppResult<()> {
        self.0.send(target.clone())?;
        Ok(())
    }
}

pub(super) fn run(first: &RefCell<State>, second: &RefCell<State>) -> AppResult<()> {
    let (send, received) = mpsc::channel();
    let mock = ShellWorker::start(move || Ok(Box::new(RecordingShell(send))), || {})?;
    let saved = first.borrow_mut().shell.replace(mock.into());
    let window = first.borrow().front;
    let other = second.borrow().front;
    let result = (|| -> AppResult<()> {
        first.borrow_mut().app.select(0, false);
        second.borrow_mut().app.select(1, false);
        let expected = input::selection(&first.borrow())?.targets;
        unsafe {
            SetFocus(window);
            SendMessageW(window, WM_KEYDOWN, VK_RETURN as usize, 0);
        }
        let mut opened = Vec::new();
        for _ in 0..expected.len() {
            opened.push(received.recv_timeout(Duration::from_secs(2))?);
        }
        if opened != expected {
            return Err("Enter 未提交去重后的跨盒选择".into());
        }
        unsafe {
            SendMessageW(window, WM_KEYDOWN, VK_RETURN as usize, 1 << 30);
        }
        // A pending virtual-folder press must block activation as well as
        // movement. No real Shell action or global keyboard injection is used.
        first.borrow_mut().pending_folder =
            Some(crate::platform::windows::runtime::folders::Press {
                id: 0,
                start: (0, 0),
                dragged: false,
            });
        unsafe {
            SendMessageW(window, WM_KEYDOWN, VK_RETURN as usize, 0);
        }
        first.borrow_mut().cancel_gesture();
        unsafe {
            SetFocus(other);
            SendMessageW(window, WM_KEYDOWN, VK_RETURN as usize, 0);
        }
        if received.recv_timeout(Duration::from_millis(100)).is_ok() {
            return Err("重复按键、手势中或非焦点窗口误执行打开".into());
        }
        Ok(())
    })();
    first.borrow_mut().shell = saved;
    result?;
    unsafe {
        SetFocus(window);
        let selected = input::selection(&first.borrow())?.targets;
        drop(shell::context_menu::bind(&selected)?);
        for (message, key) in [(WM_KEYDOWN, VK_APPS), (WM_SYSKEYDOWN, VK_F10)] {
            let mut keys = [0u8; 256];
            if key == VK_F10 {
                keys[VK_SHIFT as usize] = 0x80;
            }
            if SetKeyboardState(keys.as_ptr()) == 0 {
                return Err("菜单测试无法设置线程按键".into());
            }
            MENU_SEEN.store(false, Ordering::Relaxed);
            let timer = SetTimer(window, 0x7a11, 100, Some(dismiss_menu));
            if timer == 0 {
                return Err("菜单退出计时器创建失败".into());
            }
            SendMessageW(window, message, key as usize, 0);
            KillTimer(window, timer);
            if !MENU_SEEN.load(Ordering::Relaxed)
                || input::selection(&first.borrow())?.targets != selected
                || first.borrow().app.status.starts_with("Shell 菜单：")
            {
                return Err(format!(
                    "键盘菜单 {key} 未显示或改变跨盒选择（菜单观察={}）",
                    MENU_SEEN.load(Ordering::Relaxed)
                )
                .into());
            }
        }
        SetKeyboardState([0u8; 256].as_ptr());
    }
    println!(
        "{}",
        serde_json::json!({"enter_window_messages":"passed", "cross_box_selection":true, "repeat_gesture_focus_guards":true, "shell_backend":"recording fake", "real_app_launched":false, "apps_shift_f10_popup":"passed", "real_shell_popup_cancel":"passed"})
    );
    Ok(())
}
