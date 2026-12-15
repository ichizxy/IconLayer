use super::*;
use crate::{ole, shell};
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

#[derive(Default)]
pub(super) struct Clipboard {
    owned: RefCell<Option<Offer>>,
    external: RefCell<Option<Offer>>,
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

#[derive(Clone)]
pub(super) struct Offer {
    pub items: Vec<Bound>,
    pub cut: bool,
    pub data: IDataObject,
    active: Rc<Cell<bool>>,
    // A remaining subset is an internal retry lease. The OLE data object
    // still describes the original selection; never acknowledge a subset
    // as a successful move of that whole selection.
    pub(super) remainder: bool,
    pub(super) sequence: Option<u32>,
    clock: fn() -> u32,
}

impl Clipboard {
    pub(super) fn finish(&self, offer: &Offer, pending: Vec<Bound>, moved_all: bool) {
        let current = offer.current();
        offer.consume(current && moved_all && !offer.remainder);
        if !current || pending.is_empty() {
            return;
        }
        let mut next = offer.clone();
        next.items = pending;
        next.active = Rc::new(Cell::new(true));
        next.remainder = true;
        // Invalidate every clone of the previous offer, including its
        // outbound IDataObject. Do not overwrite a newer clipboard owner.
        let slot = if offer.sequence.is_some() {
            &self.external
        } else {
            &self.owned
        };
        let mut slot = slot.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|o| Rc::ptr_eq(&o.active, &offer.active))
        {
            *slot = Some(next);
        }
    }

    pub fn pending(&self) -> bool {
        let owned = self.owned.borrow().clone();
        owned.is_some_and(|o| o.validated().is_ok())
    }

    pub(super) fn remember(&self, owned: bool, offer: Offer) {
        let slot = if owned { &self.owned } else { &self.external };
        if let Some(old) = slot.replace(Some(offer)) {
            old.active.set(false);
        }
    }

    pub(super) fn external(&self, seq: u32) -> AppResult<Option<Offer>> {
        // An external CF_HDROP often holds only names. The same clipboard
        // sequence must never be rebound to a later occupant of a cut path.
        let old = self.external.borrow().clone();
        old.filter(|o| o.sequence == Some(seq))
            .map(Offer::validated)
            .transpose()
    }
}

impl Offer {
    #[cfg(test)]
    pub(super) fn private(items: &[Bound], cut: bool) -> AppResult<Self> {
        Ok(Self {
            items: items.to_vec(),
            cut,
            data: unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)?,
            sequence: None,
            active: Rc::new(Cell::new(true)),
            remainder: false,
            clock: || 0,
        })
    }

    fn validated(self) -> AppResult<Self> {
        if !self.active.get() || !unique(&self.items) {
            return Err("源已改变，请重新选择".into());
        }
        Ok(self)
    }

    pub fn current(&self) -> bool {
        self.active.get() && self.sequence.is_none_or(|n| n == (self.clock)())
    }

    pub fn consume(&self, ok: bool) {
        self.active.set(false);
        // We already moved the originals. Never send PerformedDropEffect=MOVE:
        // it instructs a non-optimized source to remove its originals.
        if ok {
            let _ = signal(&self.data, CFSTR_PASTESUCCEEDED, DROPEFFECT_MOVE.0);
        }
    }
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

#[test]
fn recycle_acknowledges_none_only_on_the_supplied_object() -> AppResult<()> {
    let _sta = shell::Apartment::enter()?;
    unsafe {
        let data = SHCreateDataObject(None, None, None).map_err(shell::error)?;
        signal(&data, CFSTR_PREFERREDDROPEFFECT, DROPEFFECT_MOVE.0)?;
        super::acknowledge_recycle(&data)?;
        assert!(preferred(&data)?);
        assert_ne!(data.QueryGetData(&format(CFSTR_PASTESUCCEEDED)?), S_OK);
        let mut medium = data
            .GetData(&format(CFSTR_PERFORMEDDROPEFFECT)?)
            .map_err(shell::error)?;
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
        assert_eq!(value, Some(DROPEFFECT_NONE.0));
    }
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
            Err("无法确认剪贴板传输意图".into())
        }
    }
}

impl Operations {
    pub(super) fn offer_current(&self, offer: &Offer) -> bool {
        (!self.live
            || offer.sequence.is_some()
            || unsafe { current_clipboard(offer.data.as_raw()) } == S_OK)
            && offer.current()
    }

    // Called only from an explicit menu/command. Never open or pull data
    // just to determine whether a paste action should be offered.
    pub(super) fn can_paste(&self) -> bool {
        if !self.live {
            return self.clip.pending();
        }
        let saved = self.clip.owned.borrow().clone();
        if let Some(c) = saved
            && unsafe { current_clipboard(c.data.as_raw()) } == S_OK
        {
            return c.validated().is_ok();
        }
        if let Some(c) = self.clip.external.borrow().clone()
            && c.sequence == Some(unsafe { GetClipboardSequenceNumber() })
        {
            return c.validated().is_ok();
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
        let saved = self.clip.owned.borrow().clone();
        if let Some(c) = saved
            && unsafe { current_clipboard(c.data.as_raw()) } != S_OK
        {
            c.active.set(false);
        }
    }

    pub fn cut_items(&self) -> Vec<Bound> {
        let offer = self.clip.owned.borrow().clone();
        offer
            .filter(|c| c.cut && c.active.get() && unique(&c.items))
            .map_or_else(Vec::new, |c| c.items)
    }

    pub fn cancel_cut(&self) -> AppResult<()> {
        let _running = self.enter()?;
        if let Some(c) = self.clip.owned.borrow().as_ref().filter(|c| c.cut) {
            c.active.set(false);
        }
        Ok(())
    }

    pub(super) fn publish(
        &self,
        items: &[Bound],
        cut: bool,
        check: Validate<'_>,
    ) -> AppResult<Outcome> {
        let paths = items.iter().map(|i| i.source.clone()).collect::<Vec<_>>();
        let active = Rc::new(Cell::new(true));
        let data = ole::clipboard_outbound(
            shell::data_object(&paths, self.hwnd)?,
            items.to_vec(),
            active.clone(),
        )?;
        signal(
            &data,
            CFSTR_PREFERREDDROPEFFECT,
            if cut {
                DROPEFFECT_MOVE
            } else {
                DROPEFFECT_COPY
            }
            .0,
        )?;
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
        self.clip.remember(
            true,
            Offer {
                items: items.to_vec(),
                cut,
                data,
                active,
                remainder: false,
                sequence: None,
                clock: || 0,
            },
        );
        Ok(Outcome::done(items.len()))
    }

    pub(super) fn offer(&self) -> AppResult<Offer> {
        let saved = self.clip.owned.borrow().clone();
        if let Some(c) = saved {
            if !self.live {
                return c.validated();
            }
            match unsafe { current_clipboard(c.data.as_raw()) } {
                S_OK => return c.validated(),
                S_FALSE => c.active.set(false),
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
        let seq = clock();
        if seq == 0 {
            return Err("剪贴板不可用".into());
        }
        if let Some(offer) = self.clip.external(seq)? {
            return Ok(offer);
        }
        let data = read()?;
        let items = ole::clipboard_files(&data)?;
        let cut = preferred(&data)?;
        if seq != clock() || !unique(&items) {
            return Err("剪贴板或源已改变".into());
        }
        let offer = Offer {
            items,
            cut,
            data,
            active: Rc::new(Cell::new(true)),
            remainder: false,
            sequence: Some(seq),
            clock,
        };
        self.clip.remember(false, offer.clone());
        Ok(offer)
    }
}
