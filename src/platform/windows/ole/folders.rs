//! Local display-only format. Never advertises a file path or Shell PIDL.
use super::data::Medium;
pub(in crate::platform::windows) use crate::application::folder_drag::FolderTicket;
use windows::{
    Win32::{
        Foundation::S_OK,
        System::{Com::*, DataExchange::RegisterClipboardFormatW, Memory::*},
        UI::Shell::SHCreateDataObject,
    },
    core::w,
};
fn format() -> Result<FORMATETC, String> {
    let id = unsafe { RegisterClipboardFormatW(w!("DesktopOrganizer.VirtualFolder.v1")) };
    if id == 0 {
        return Err("无法注册虚拟文件夹格式".into());
    }
    Ok(FORMATETC {
        cfFormat: id as u16,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    })
}
fn encode(ticket: FolderTicket) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(b"DBVF");
    bytes[4..8].copy_from_slice(&std::process::id().to_le_bytes());
    bytes[8..16].copy_from_slice(&ticket.group.to_le_bytes());
    bytes[16..24].copy_from_slice(&ticket.serial.to_le_bytes());
    bytes[24..32].copy_from_slice(&ticket.revision.to_le_bytes());
    bytes
}
fn decode(bytes: &[u8]) -> Result<FolderTicket, String> {
    if bytes.len() != 32
        || &bytes[..4] != b"DBVF"
        || u32::from_le_bytes(bytes[4..8].try_into().unwrap()) != std::process::id()
    {
        return Err("虚拟文件夹数据不是本进程格式".into());
    }
    let ticket = FolderTicket {
        group: u64::from_le_bytes(bytes[8..16].try_into().unwrap()),
        serial: u64::from_le_bytes(bytes[16..24].try_into().unwrap()),
        revision: u64::from_le_bytes(bytes[24..32].try_into().unwrap()),
    };
    if ticket.serial == 0 {
        return Err("虚拟文件夹会话编号无效".into());
    }
    Ok(ticket)
}
pub(in crate::platform::windows) fn supports(data: &IDataObject) -> bool {
    format().is_ok_and(|f| unsafe { data.QueryGetData(&f) == S_OK })
}
pub(in crate::platform::windows) fn create(ticket: FolderTicket) -> Result<IDataObject, String> {
    let bytes = encode(ticket);
    let format = format()?;
    // SAFETY: fixed bytes are copied to an owned movable allocation. SetData
    // consumes it only on success; Medium releases every failure path.
    unsafe {
        let data: IDataObject = SHCreateDataObject(None, None, None).map_err(|e| e.to_string())?;
        let memory =
            GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()).map_err(|e| e.to_string())?;
        let mut medium = Medium(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        });
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return Err("无法写入虚拟文件夹数据".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast(), bytes.len());
        let _ = GlobalUnlock(memory);
        data.SetData(&format, &medium.0, true)
            .map_err(|e| e.to_string())?;
        medium.0 = Default::default();
        Ok(data)
    }
}
/// Called only after matching the active local IUnknown identity; no external
/// delayed-rendering object is asked to materialize this private data.
pub(in crate::platform::windows) fn read(data: &IDataObject) -> Result<FolderTicket, String> {
    unsafe {
        let medium = Medium(data.GetData(&format()?).map_err(|e| e.to_string())?);
        if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
            return Err("虚拟文件夹数据介质无效".into());
        }
        let memory = medium.0.u.hGlobal;
        let size = GlobalSize(memory);
        if !(32..=64).contains(&size) {
            return Err("虚拟文件夹数据大小无效".into());
        }
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return Err("无法读取虚拟文件夹数据".into());
        }
        let result = decode(std::slice::from_raw_parts(pointer.cast(), 32));
        let _ = GlobalUnlock(memory);
        result
    }
}
#[cfg(test)]
mod checks;
