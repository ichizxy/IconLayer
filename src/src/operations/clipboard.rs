use super::*;
use crate::{ole, shell};
use file_policy::clipboard::{self as policy, AccessError};
use std::{collections::HashMap, rc::Rc};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, DataExchange::*, Memory::*, Ole::*},
        UI::Shell::*,
    },
    core::{HRESULT, Interface, PCWSTR},
};

// windows-rs turns S_FALSE into Ok(()) for this API. Ownership requires S_OK.
#[link(name = "ole32")]
unsafe extern "system" {
    #[link_name = "OleIsCurrentClipboard"]
    fn current_clipboard(object: *mut std::ffi::c_void) -> HRESULT;
}

pub(super) type Clipboard = policy::Clipboard<Bound, IDataObject>;
pub(super) type Offer = Rc<policy::Offer<Bound, IDataObject>>;
pub(super) const UNKNOWN_EFFECT: &str = "无法确认剪贴板传输意图";

fn access_error(error: AccessError<String>) -> String {
    match error {
        AccessError::Unavailable => "剪贴板不可用".into(),
        AccessError::InvalidSource => "源已改变，请重新选择".into(),
        AccessError::Changed => "剪贴板或源已改变".into(),
        AccessError::Host(message) => message,
    }
}

// cut_items() validates that each source occurs once. Index by that exact
// spelling and compare the full version, not just a file or hard-link ID.
pub(crate) fn cut_ids(
    staged: &[Bound],
    items: &[crate::Item],
    stamps: &[Option<snapshot::Stamp>],
) -> Vec<usize> {
    if staged.is_empty() {
        return Vec::new();
    }
    let versions = staged
        .iter()
        .map(|b| (&b.source, b.version))
        .collect::<HashMap<_, _>>();
    items
        .iter()
        .enumerate()
        .filter_map(|(id, item)| (versions.get(&item.source) == Some(&stamps[id])).then_some(id))
        .collect()
}

fn validated(offer: Offer) -> AppResult<Offer> {
    offer
        .valid(unique)
        .then_some(offer)
        .ok_or_else(|| access_error(AccessError::InvalidSource))
}

// We already moved the originals. PerformedDropEffect=MOVE would ask a
// non-optimized provider to delete its originals again.
pub(super) fn acknowledge_move(data: &IDataObject) {
    let _ = signal(data, CFSTR_PASTESUCCEEDED, DROPEFFECT_MOVE.0);
}

fn format(name: PCWSTR) -> AppResult<FORMATETC> {
    let id = unsafe { RegisterClipboardFormatW(name) };
    if id == 0 {
        return Err("不支持此剪贴板格式".into());
    }
    Ok(FORMATETC {
        cfFormat: id as u16,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    })
}

pub(super) fn signal(data: &IDataObject, name: PCWSTR, value: u32) -> AppResult<()> {
    let fmt = format(name)?;
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, 4).map_err(shell::error)?;
        let mut medium = STGMEDIUM {
            tymed: fmt.tymed,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        };
        let p = GlobalLock(memory).cast::<u32>();
        if p.is_null() {
            ReleaseStgMedium(&mut medium);
            return Err("无法写入传输标记".into());
        }
        p.write_unaligned(value);
        let _ = GlobalUnlock(memory);
        if let Err(e) = data.SetData(&fmt, &medium, true) {
            ReleaseStgMedium(&mut medium);
            return Err(shell::error(e));
        }
    }
    Ok(())
}

// Recycling was performed by the target. A MOVE receipt could instruct
// the source to delete the originals a second time.
pub(crate) fn acknowledge_recycle(data: &IDataObject) -> AppResult<()> {
    signal(data, CFSTR_PERFORMEDDROPEFFECT, DROPEFFECT_NONE.0)
}

#[cfg(test)]
fn receipt(data: &IDataObject, name: PCWSTR) -> AppResult<Option<u32>> {
    unsafe {
        let fmt = format(name)?;
        if data.QueryGetData(&fmt) != S_OK {
            return Ok(None);
        }
        let mut medium = data.GetData(&fmt).map_err(shell::error)?;
        assert_eq!(medium.tymed, fmt.tymed);
        let handle = medium.u.hGlobal;
        let raw = GlobalLock(handle).cast::<u32>();
        let value = if !raw.is_null() && GlobalSize(handle) >= 4 {
            Some(raw.read_unaligned())
        } else {
            None
        };
        if !raw.is_null() {
            let _ = GlobalUnlock(handle);
        }
        ReleaseStgMedium(&mut medium);
        assert!(value.is_some());
        Ok(value)
    }
}

#[cfg(test)]
pub(super) fn assert_move_receipt(offer: &Offer, moved: bool) -> AppResult<()> {
    assert_eq!(receipt(&offer.data, CFSTR_PERFORMEDDROPEFFECT)?, None);
    assert_eq!(
        receipt(&offer.data, CFSTR_PASTESUCCEEDED)?,
        moved.then_some(DROPEFFECT_MOVE.0)
    );
    Ok(())
}

#[test]
fn recycle_acknowledges_none_only_on_the_supplied_object() -> AppResult<()> {
    let _sta = shell::Apartment::enter()?;
    let data = unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)?;
    signal(&data, CFSTR_PREFERREDDROPEFFECT, DROPEFFECT_MOVE.0)?;
    super::acknowledge_recycle(&data)?;
    assert!(preferred(&data)?);
    assert_eq!(receipt(&data, CFSTR_PASTESUCCEEDED)?, None);
    assert_eq!(
        receipt(&data, CFSTR_PERFORMEDDROPEFFECT)?,
        Some(DROPEFFECT_NONE.0)
    );
    Ok(())
}

pub(super) fn preferred(data: &IDataObject) -> AppResult<bool> {
    let fmt = format(CFSTR_PREFERREDDROPEFFECT)?;
    unsafe {
        if data.QueryGetData(&fmt) != S_OK {
            return Ok(false);
        }
        let mut medium = data.GetData(&fmt).map_err(shell::error)?;
        let mut value = 0;
        if medium.tymed == fmt.tymed {
            let memory = medium.u.hGlobal;
            if GlobalSize(memory) >= 4 {
                let p = GlobalLock(memory).cast::<u32>();
                if !p.is_null() {
                    value = p.read_unaligned();
                    let _ = GlobalUnlock(memory);
                }
            }
        }
        ReleaseStgMedium(&mut medium);
        if value == DROPEFFECT_MOVE.0 {
            Ok(true)
        } else if value & DROPEFFECT_COPY.0 != 0 && value & DROPEFFECT_MOVE.0 == 0 {
            Ok(false)
        } else {
            Err(UNKNOWN_EFFECT.into())
        }
    }
}

impl Operations {
    #[cfg(test)]
    pub(super) fn private_offer(&self, items: &[Bound], cut: bool) -> AppResult<Offer> {
        if self.live {
            return Err("需要隔离测试".into());
        }
        self.clip
            .publish(items.to_vec(), cut, |_| {
                unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)
            })
            .map_err(access_error)
    }

    pub(super) fn offer_current(&self, offer: &Offer) -> bool {
        (!self.live
            || offer.is_external()
            || unsafe { current_clipboard(offer.data.as_raw()) } == S_OK)
            && offer.current()
    }

    // Called only from an explicit menu/command. Never open or pull data
    // just to determine whether a paste action should be offered.
    pub(super) fn can_paste(&self) -> bool {
        if let Some(c) = self.clip.owned()
            && (!self.live || unsafe { current_clipboard(c.data.as_raw()) } == S_OK)
        {
            return c.valid(unique);
        }
        if !self.live {
            return false;
        }
        if let Some(c) = self
            .clip
            .external(|| unsafe { GetClipboardSequenceNumber() })
        {
            return c.valid(unique);
        }
        unsafe {
            let ids = RegisterClipboardFormatW(CFSTR_SHELLIDLIST);
            IsClipboardFormatAvailable(CF_HDROP.0.into()).is_ok()
                || (ids != 0 && IsClipboardFormatAvailable(ids).is_ok())
        }
    }

    pub fn ownership_changed(&self) {
        if !self.live {
            return;
        }
        if let Some(c) = self.clip.owned()
            && unsafe { current_clipboard(c.data.as_raw()) } != S_OK
        {
            c.revoke();
        }
    }

    pub fn cut_items(&self) -> Vec<Bound> {
        self.clip.cut_items(unique)
    }

    pub fn cancel_cut(&self) -> AppResult<()> {
        let _running = self.enter()?;
        self.clip.cancel_cut();
        Ok(())
    }

    pub(super) fn publish(
        &self,
        items: &[Bound],
        cut: bool,
        check: Validate<'_>,
    ) -> AppResult<Outcome> {
        let paths = items.iter().map(|i| i.source.clone()).collect::<Vec<_>>();
        self.clip
            .publish(items.to_vec(), cut, |active| {
                let data = ole::clipboard_outbound(
                    shell::data_object(&paths, self.hwnd)?,
                    items.to_vec(),
                    active,
                )?;
                let effect = if cut {
                    DROPEFFECT_MOVE
                } else {
                    DROPEFFECT_COPY
                };
                signal(&data, CFSTR_PREFERREDDROPEFFECT, effect.0)?;
                if preferred(&data)? != cut {
                    return Err("剪贴板未保留操作类型".into());
                }
                check()?;
                if !unique(items) {
                    return Err("源已改变".into());
                }
                if self.live {
                    unsafe { OleSetClipboard(&data).map_err(shell::error)? };
                }
                Ok(data)
            })
            .map_err(access_error)?;
        Ok(Outcome::done(items.len()))
    }

    pub(super) fn offer(&self) -> AppResult<Offer> {
        if let Some(c) = self.clip.owned() {
            if !self.live {
                return validated(c);
            }
            match unsafe { current_clipboard(c.data.as_raw()) } {
                S_OK => return validated(c),
                S_FALSE => c.revoke(),
                _ => return Err("无法确认剪贴板所有权".into()),
            }
        }
        if !self.live {
            return Err("没有可粘贴的项目".into());
        }
        self.read_external(
            || unsafe { GetClipboardSequenceNumber() },
            || unsafe { OleGetClipboard().map_err(shell::error) },
        )
    }

    pub(super) fn read_external(
        &self,
        clock: fn() -> u32,
        read: impl FnOnce() -> AppResult<IDataObject>,
    ) -> AppResult<Offer> {
        self.clip
            .read_external(
                clock,
                || {
                    let data = read()?;
                    Ok((ole::clipboard_files(&data)?, data))
                },
                preferred,
                unique,
            )
            .map_err(access_error)
    }
}
