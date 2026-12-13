// Windows marshals bounded WM_COPYDATA buffers. The CLI does not open a
// second model or write the layout file behind a running Window.
use super::*;
use organizer::{BoxId, Command, TileKey};
use serde::Deserialize;
use std::io::Read;
use windows::{
    Win32::{Foundation::HANDLE, System::DataExchange::COPYDATASTRUCT},
    core::PCWSTR,
};

pub(super) const PREVIEW_CLASS: PCWSTR = w!("DesktopOrganizer.DesktopDrawing.Preview.v1");
const CLIENT_CLASS: PCWSTR = w!("DesktopOrganizer.DesktopDrawing.Agent.v1");
const ROUTE: PCWSTR = w!("DesktopOrganizer.OrganizeLayer.v1");
const REQUEST: usize = 0x444f_5231;
const REPLY: usize = 0x444f_4131;
const REQUEST_LIMIT: usize = 128 * 1024;
const REPLY_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Snapshot {
        version: u32,
    },
    SetVisibility {
        version: u32,
        visible: bool,
    },
    LinkPaths {
        version: u32,
        paths: Vec<PathBuf>,
        home: Home,
        if_revision: Option<u64>,
    },
    PinPaths {
        version: u32,
        paths: Vec<PathBuf>,
        id: BoxId,
        before: Option<TileKey>,
        if_revision: Option<u64>,
    },
    Commit {
        version: u32,
        command: Command,
        if_revision: Option<u64>,
    },
}

impl Request {
    fn version(&self) -> u32 {
        match self {
            Self::Snapshot { version }
            | Self::SetVisibility { version, .. }
            | Self::Commit { version, .. }
            | Self::LinkPaths { version, .. }
            | Self::PinPaths { version, .. } => *version,
        }
    }
}
pub(super) fn set_route(controller: HWND, layer: HWND) -> Result<()> {
    unsafe { SetPropW(controller, ROUTE, Some(HANDLE(layer.0)))? };
    Ok(())
}

pub(super) fn route(controller: HWND, sender: WPARAM, data: LPARAM) -> LRESULT {
    let layer = HWND(unsafe { GetPropW(controller, ROUTE) }.0);
    if layer.is_invalid() {
        return LRESULT(0);
    }
    // Same UI thread: no second interprocess forwarding or private pointer.
    unsafe { SendMessageW(layer, WM_COPYDATA, Some(sender), Some(data)) }
}

fn payload<T>(
    raw: LPARAM,
    magic: usize,
    limit: usize,
    parse: impl FnOnce(&[u8]) -> T,
) -> Option<T> {
    if raw.0 == 0 {
        return None;
    }
    // Call only from the relevant WM_COPYDATA receiver while Win32 owns the buffer.
    let data = unsafe { &*(raw.0 as *const COPYDATASTRUCT) };
    let len = data.cbData as usize;
    if data.dwData != magic || len == 0 || len > limit || data.lpData.is_null() {
        return None;
    }
    Some(parse(unsafe {
        std::slice::from_raw_parts(data.lpData.cast(), len)
    }))
}

fn send_to(target: HWND, from: HWND, magic: usize, bytes: &[u8], timeout: u32) -> bool {
    let data = COPYDATASTRUCT {
        dwData: magic,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr().cast_mut().cast(),
    };
    let mut value = 0;
    let delivered = unsafe {
        SendMessageTimeoutW(
            target,
            WM_COPYDATA,
            WPARAM(from.0 as usize),
            LPARAM((&data as *const COPYDATASTRUCT) as isize),
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            timeout,
            Some(&mut value),
        )
        .0
    };
    delivered != 0 && value == 1
}

impl Window {
    pub(super) fn organizer_request(&self, window: HWND, from: WPARAM, data: LPARAM) -> LRESULT {
        let sender = HWND(from.0 as *mut _);
        if sender == window || !unsafe { IsWindow(Some(sender)) }.as_bool() {
            return LRESULT(0);
        }
        let mut class = [0u16; 96];
        let length = unsafe { GetClassNameW(sender, &mut class) } as usize;
        if length == 0 || &class[..length] != unsafe { CLIENT_CLASS.as_wide() } {
            return LRESULT(0);
        }
        let Some(request) = payload(data, REQUEST, REQUEST_LIMIT, |bytes| {
            serde_json::from_slice::<Request>(bytes)
        }) else {
            return LRESULT(0);
        };
        let result = request
            .map_err(Into::into)
            .and_then(|request| self.organizer_reply(window, request));
        let response = result.unwrap_or_else(|error: Box<dyn std::error::Error>| {
            json!({"version":1,"ok":false,"error":error.to_string()})
        });
        let Ok(bytes) = serde_json::to_vec(&response) else {
            return LRESULT(0);
        };
        if bytes.len() > REPLY_LIMIT {
            return LRESULT(0);
        }
        LRESULT(send_to(sender, window, REPLY, &bytes, 750) as isize)
    }

    fn organizer_reply(&self, window: HWND, request: Request) -> Result<Value> {
        if request.version() != 1 {
            return Err("不支持此收纳协议版本；请用 --organizer-help".into());
        }
        let request = match request {
            Request::SetVisibility { visible, .. } => {
                self.set_content_visible(visible)?;
                return self.read_session(None);
            }
            Request::LinkPaths {
                paths,
                home,
                if_revision,
                ..
            } => {
                let commit = self.link_paths(window, paths, home, if_revision)?;
                return self.read_session(Some(commit));
            }
            Request::PinPaths {
                paths,
                id,
                before,
                if_revision,
                ..
            } => {
                let commit = self.pin_paths(window, paths, id, before, if_revision)?;
                return self.read_session(Some(commit));
            }
            request => request,
        };
        let mut state = self
            .model
            .try_borrow_mut()
            .map_err(|_| "桌面正忙，请重新读取后再试")?;
        let workspace = state
            .organizer
            .as_ref()
            .ok_or("收纳只在正式桌面的主显示器或正式预览中可用")?;
        let commit = match request {
            Request::Snapshot { .. } => None,
            Request::SetVisibility { .. }
            | Request::LinkPaths { .. }
            | Request::PinPaths { .. } => unreachable!(),
            Request::Commit {
                command,
                if_revision,
                ..
            } => {
                if self.busy.get() || state.tracking() {
                    return Err("桌面正在处理输入；请在完成当前操作后重试".into());
                }
                if if_revision.is_some_and(|expected| expected != workspace.model.revision()) {
                    return Err("布局版本已变；请重新读取快照".into());
                }
                if matches!(
                    command,
                    Command::SetPinned { .. }
                        | Command::CreateBox { .. }
                        | Command::AttachExternal { .. }
                ) {
                    return Err("此命令未开放给桌面收纳；请用 --organizer-help 查看可用命令".into());
                }
                if matches!(&command, Command::PinItems {sources, ..} if !sources.is_empty()) {
                    return Err("固定外部路径请用 pin_paths，让 Windows 验证源对象".into());
                }
                let commit = match command {
                    Command::SetIcon { item, icon } => state.set_art(&*self.host, item, icon)?,
                    command => state.commit_organizer(command)?,
                };
                if commit.change.is_some() {
                    unsafe {
                        let _ = InvalidateRect(Some(window), None, false);
                    }
                }
                Some(commit)
            }
        };
        let workspace = state.organizer.as_ref().unwrap();
        let response = json!({"version":1,"ok":true,"snapshot":workspace.model.snapshot(),
            "ui":state.organizer_ui(),"can_undo":workspace.model.can_undo(),"commit":commit,"last_action":state.last,"content_visible":state.content_visible(),"visibility_layers":state.visibility_layers()});
        drop(state);
        if commit.is_some() {
            self.host.install_external(&self.model.borrow().entries);
            self.report();
        }
        Ok(response)
    }

    fn read_session(&self, commit: Option<organizer::Commit>) -> Result<Value> {
        let model = self.model.borrow();
        let workspace = model.organizer.as_ref().ok_or("当前没有收纳图层")?;
        Ok(
            json!({"version":1,"ok":true,"snapshot":workspace.model.snapshot(),
                "ui":model.organizer_ui(),"can_undo":workspace.model.can_undo(),"commit":commit, "last_action":model.last,"content_visible":model.content_visible(),"visibility_layers":model.visibility_layers()}),
        )
    }
}

pub(crate) fn help() {
    const HELP: &str = r#"desktop-drawing --organizer JSON|- [--preview-pid PID]
  不启动新桌面。默认连接当前 Windows 桌面的正式会话；预览必须显式指定 PID。
  读取: {"version":1,"op":"snapshot"}
  会话显隐: {"version":1,"op":"set_visibility","visible":false}；true 恢复，不保存到布局。
  写入: {"version":1,"op":"commit","if_revision":7,"command":{"kind":"undo"}}
  command: add_box(title,bounds), rename_box(id,title), set_box_bounds(id,bounds), set_box_background(id,background), dissolve_box(id),
  background: "opaque"、"translucent" 或 "transparent"；不改变归属或位置。
           place_items(items,home,before?), place_box_items(id,items,before?), move_box_reference(from,to,item,before?),
           set_desktop_placement_mode(mode), move_desktop_items(items,position),
           set_icon(item,icon), forget_external(item), undo
           add_dock(title,bounds,settings?), set_container_form(id,form,first_box_bounds?),
           set_dock_settings(id,settings), pin_items(id,items,before?), unpin_item(id,item),
           add_separator(id,before?), remove_separator(id,separator), move_container_tile(id,key,before?)
  form: "box" 或 "dock"；settings: {"edge":"bottom","auto_hide":false}（四边 left/top/right/bottom）。
  固定使用快照中的稳定 ID 数组；key/before: {"kind":"item","item":"…"} 或 {"kind":"separator","id":1}。
  ui.docks 提供边缘触发区、实际绘制和命中矩形、页与动画状态；固定始终不改项目归属。
  bounds: {"x":100,"y":80,"width":256,"height":232}，单位为 96-DPI 逻辑像素。
  items: [{"item":"快照中的稳定 ID","position":{"x":96,"y":80}}]；position 仅对散放有效。
  桌面摆放 mode: "grid"（对齐网格）或 "free"（任意位置）。move_desktop_items 的 items 是稳定 ID 数组，
  position 是首项的期望格左上角（96-DPI 逻辑像素）；使用当前摆放模式，不模拟指针命中。place_items 保留精确写入。
  home: {"kind":"desktop"} 或 {"kind":"box","box_id":1}。place_items 的 before 是项目 ID；
  place_box_items 使用稳定项目 ID 数组、用 tile key 指定插入锚点。move_box_reference 只移动盒内引用，不改变源归属。
  正式桌面也接受 op=link_paths，提供 paths（绝对 Shell 路径数组）、home、if_revision（可选）。
  从外部固定到 Dock: op=pin_paths，提供 paths、Dock 的 id、before（可选）、if_revision（可选）。
  icon: PNG/JPG/BMP/ICO 绝对路径，或 null 恢复默认图标；样例只读夹具内图像。
  结果在 stdout：ok、snapshot、ui、can_undo、commit；失败返回非零状态。"#;
    println!("{HELP}");
}

struct Client {
    expected_process: u32,
    response: Option<Value>,
}

unsafe extern "system" fn receive(
    window: HWND,
    message: u32,
    sender: WPARAM,
    data: LPARAM,
) -> LRESULT {
    unsafe {
        let client = (GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Client).as_mut();
        if message == WM_COPYDATA
            && let Some(client) = client
            && client.response.is_none()
        {
            let mut pid = 0;
            GetWindowThreadProcessId(HWND(sender.0 as *mut _), Some(&mut pid));
            if pid != client.expected_process {
                return LRESULT(0);
            }
            let response = payload(data, REPLY, REPLY_LIMIT, |bytes| {
                serde_json::from_slice::<Value>(bytes)
            });
            if let Some(Ok(value)) = response {
                client.response = Some(value);
                return LRESULT(1);
            }
            return LRESULT(0);
        }
        DefWindowProcW(window, message, sender, data)
    }
}

pub(crate) fn run(arguments: &[std::ffi::OsString]) -> Result<()> {
    let (body, preview_pid) = match arguments {
        [body] => (body, None),
        [body, option, pid] if option == "--preview-pid" => (
            body,
            Some(pid.to_str().ok_or("预览 PID 无效")?.parse::<u32>()?),
        ),
        _ => {
            return Err("用法：--organizer JSON|- [--preview-pid PID]；见 --organizer-help".into());
        }
    };
    let mut bytes = Vec::new();
    if body == "-" {
        std::io::stdin()
            .take(REQUEST_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)?;
    } else {
        bytes.extend_from_slice(body.to_str().ok_or("请求必须是 JSON 文本")?.as_bytes());
    }
    if bytes.len() > REQUEST_LIMIT {
        return Err("收纳请求太长".into());
    }
    // Fail before contacting a window for an invalid request.
    let _: Request = serde_json::from_slice(&bytes)?;
    let target = match preview_pid {
        None => attached::organizer_control().ok_or("没有正在运行的正式桌面")?,
        Some(pid) => preview_window(pid).ok_or("当前 Windows 桌面没有此 PID 的正式预览")?,
    };
    let response = exchange(target, &bytes)?;
    println!("{}", serde_json::to_string(&response)?);
    if response["ok"] == true {
        Ok(())
    } else {
        Err(response["error"]
            .as_str()
            .unwrap_or("收纳请求失败")
            .to_owned()
            .into())
    }
}

fn exchange(target: HWND, bytes: &[u8]) -> Result<Value> {
    unsafe {
        let mut expected_process = 0;
        GetWindowThreadProcessId(target, Some(&mut expected_process));
        let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
            std::ptr::null(),
        ));
        if RegisterClassW(&WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(receive),
            lpszClassName: CLIENT_CLASS,
            ..Default::default()
        }) == 0
        {
            return Err(windows::core::Error::from_thread().into());
        }
        let run = (|| -> Result<Value> {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLIENT_CLASS,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )?;
            let mut client = Client {
                expected_process,
                response: None,
            };
            SetWindowLongPtrW(window, GWLP_USERDATA, (&mut client as *mut Client) as isize);
            // Do not use SMTO_BLOCK; the server replies to this window during
            // the call, including across two independently launched processes.
            let success = send_to(target, window, REQUEST, bytes, 2500);
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            let _ = DestroyWindow(window);
            if success {
                client.response.ok_or_else(|| "没有收到收纳响应".into())
            } else {
                Err("当前会话没有响应收纳请求；重新读取快照确认状态".into())
            }
        })();
        let _ = UnregisterClassW(CLIENT_CLASS, Some(instance));
        run
    }
}

#[cfg(test)]
pub(super) fn exchange_for_test(target: HWND, request: &Value) -> Result<Value> {
    exchange(target, &serde_json::to_vec(request)?)
}

fn preview_window(pid: u32) -> Option<HWND> {
    let mut previous = None;
    loop {
        let window = unsafe { FindWindowExW(None, previous, PREVIEW_CLASS, None) }.ok()?;
        let mut actual = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut actual));
        }
        if actual == pid && actual != 0 {
            return Some(window);
        }
        previous = Some(window);
    }
}
