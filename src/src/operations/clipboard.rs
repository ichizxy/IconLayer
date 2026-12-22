use super::*;
use crate::{ole, shell};
use file_policy::clipboard::{self as policy, AccessError};
use std::{collections::HashMap, ffi::OsString, os::windows::ffi::OsStringExt, rc::Rc};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, DataExchange::*, Memory::*, Ole::*, Threading::GetCurrentThreadId},
        UI::{Shell::*, WindowsAndMessaging::GetWindowThreadProcessId},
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

pub(super) struct ShellCut {
    sequence: Cell<u32>,
    owner: Option<HWND>,
    items: Vec<Bound>,
}

// OleIsCurrentClipboard requires the publishing pointer, not the consumer
// proxy returned by OleGetClipboard. Only trust a publisher on our own STA.
fn local_owner() -> Option<HWND> {
    unsafe {
        let owner = GetClipboardOwner().ok()?;
        (GetWindowThreadProcessId(owner, None) == GetCurrentThreadId()).then_some(owner)
    }
}

trait LockedClipboard {
    fn owner(&self) -> Option<HWND>;
    fn sequence(&self) -> u32;
    fn move_effect(&self) -> AppResult<bool>;
    fn files(&self, count: usize) -> AppResult<Vec<OsString>>;
    fn empty(&self) -> AppResult<()>;
}

struct OpenBoard(HWND);

impl OpenBoard {
    fn open(hwnd: HWND) -> AppResult<Self> {
        unsafe { OpenClipboard(Some(hwnd)) }.map_err(shell::error)?;
        Ok(Self(hwnd))
    }
}

impl Drop for OpenBoard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

impl LockedClipboard for OpenBoard {
    fn owner(&self) -> Option<HWND> {
        (unsafe { GetOpenClipboardWindow() }.ok()? == self.0).then(local_owner)?
    }

    fn sequence(&self) -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }

    fn move_effect(&self) -> AppResult<bool> {
        let id = format(CFSTR_PREFERREDDROPEFFECT)?.cfFormat;
        let handle = unsafe { GetClipboardData(id.into()) }.map_err(shell::error)?;
        Ok(effect(HGLOBAL(handle.0)) == DROPEFFECT_MOVE.0)
    }

    fn files(&self, count: usize) -> AppResult<Vec<OsString>> {
        let handle = unsafe { GetClipboardData(CF_HDROP.0.into()) }.map_err(shell::error)?;
        let drop = HDROP(handle.0);
        if unsafe { DragQueryFileW(drop, u32::MAX, None) } as usize != count {
            return Err(CUT_CHANGED.into());
        }
        (0..count as u32)
            .map(|index| {
                let len = unsafe { DragQueryFileW(drop, index, None) };
                if !(1..32768).contains(&len) {
                    return Err(CUT_CHANGED.into());
                }
                let mut buf = vec![0; len as usize + 1];
                if unsafe { DragQueryFileW(drop, index, Some(&mut buf)) } != len {
                    return Err(CUT_CHANGED.into());
                }
                Ok(OsString::from_wide(&buf[..len as usize]))
            })
            .collect()
    }

    fn empty(&self) -> AppResult<()> {
        unsafe { EmptyClipboard() }.map_err(shell::error)
    }
}

const CUT_CHANGED: &str = "无法核实原剪切内容，未取消剪切";

#[test]
fn shell_cut_marks_are_scoped_to_one_publication_without_owning_the_data() -> AppResult<()> {
    let ops = Operations::new(HWND::default(), false)?;
    let items = [Bound::item("fixture".into(), None)];
    ops.observe_publication(true, &items, 4, 4, None);
    assert!(ops.cut_items().is_empty());
    ops.observe_publication(true, &items, 4, 5, None);
    ops.reconcile_shell_cut(5);
    assert_eq!(ops.cut_items(), items);
    assert!(ops.clip.owned().is_none());
    ops.reconcile_shell_cut(6);
    assert!(ops.cut_items().is_empty());
    ops.observe_publication(true, &items, 6, 7, None);
    ops.observe_publication(false, &items, 7, 8, None);
    assert!(ops.cut_items().is_empty());
    ops.observe_publication(true, &items, 8, 9, None);
    assert!(ops.cancel_cut().is_err());
    assert_eq!(ops.cut_items(), items);
    Ok(())
}

#[test]
fn escape_cancels_only_the_verified_move_under_the_clipboard_lock() -> AppResult<()> {
    struct Board<'a> {
        owner: Cell<HWND>,
        sequence: Cell<u32>,
        effect: Option<bool>,
        files: Vec<OsString>,
        after_files: &'a dyn Fn(),
        failed_empty_advance: Option<u32>,
        reads: Cell<usize>,
        can_move: Cell<bool>,
    }

    impl LockedClipboard for &Board<'_> {
        fn owner(&self) -> Option<HWND> {
            Some(self.owner.get())
        }

        fn sequence(&self) -> u32 {
            self.sequence.get()
        }

        fn move_effect(&self) -> AppResult<bool> {
            self.reads.set(self.reads.get() + 1);
            self.sequence.set(self.sequence.get() + 1); // delayed rendering
            self.effect.ok_or_else(|| UNKNOWN_EFFECT.into())
        }

        fn files(&self, _: usize) -> AppResult<Vec<OsString>> {
            (self.after_files)();
            Ok(self.files.clone())
        }

        fn empty(&self) -> AppResult<()> {
            if let Some(advance) = self.failed_empty_advance {
                self.sequence.set(self.sequence.get() + advance);
                return Err("busy".into());
            }
            self.can_move.set(false);
            Ok(())
        }
    }

    let ops = Operations::new(HWND::default(), false)?;
    let items = ["a", "中文 b"].map(|path| Bound::item(path.into(), None));
    let owner = HWND(1 as _);
    let replacement = || ops.observe_publication(true, &items[..1], 5, 6, Some(owner));
    let mut board = Board {
        owner: Cell::new(owner),
        sequence: Cell::new(5),
        effect: Some(true),
        files: vec!["中文 b".into(), "a".into()],
        after_files: &|| {},
        failed_empty_advance: None,
        reads: Cell::new(0),
        can_move: Cell::new(true),
    };
    ops.observe_publication(true, &items, 4, 5, None);
    assert!(
        ops.cancel_with::<&Board>(|| panic!("foreign publisher"))
            .is_err()
    );
    ops.observe_publication(true, &items, 4, 5, Some(owner));
    assert!(ops.cancel_cut().is_err()); // isolation
    assert!(ops.cancel_with::<&Board>(|| Err("busy".into())).is_err());
    board.owner.set(HWND(2 as _));
    assert!(ops.cancel_with(|| Ok(&board)).is_err());
    board.owner.set(owner);
    board.sequence.set(6);
    assert!(ops.cancel_with(|| Ok(&board)).is_err());
    assert_eq!(board.reads.get(), 0);
    for effect in [None, Some(false)] {
        board.sequence.set(5);
        board.effect = effect;
        assert!(ops.cancel_with(|| Ok(&board)).is_err());
    }
    board.effect = Some(true);
    for path in ["other", "a"] {
        board.sequence.set(5);
        board.files[0] = path.into();
        assert!(ops.cancel_with(|| Ok(&board)).is_err());
    }
    board.files[0] = "中文 b".into();
    board.sequence.set(5);
    board.after_files = &replacement;
    assert!(ops.cancel_with(|| Ok(&board)).is_err());
    assert_eq!(ops.cut_items(), &items[..1]);
    assert!(board.can_move.get());

    ops.observe_publication(true, &items, 4, 5, Some(owner));
    board.after_files = &|| {};
    board.sequence.set(5);
    board.failed_empty_advance = Some(1); // changed after rendering, not ours
    assert!(ops.cancel_with(|| Ok(&board)).is_err());
    ops.reconcile_shell_cut(board.sequence.get());
    assert!(ops.cut_items().is_empty());
    assert!(board.can_move.get());

    ops.observe_publication(true, &items, 4, 5, Some(owner));
    board.sequence.set(5);
    board.failed_empty_advance = Some(0); // only rendering changed the sequence
    assert!(ops.cancel_with(|| Ok(&board)).is_err());
    assert!(board.can_move.get());
    assert_eq!(board.sequence.get(), 6);
    ops.reconcile_shell_cut(board.sequence.get());
    assert_eq!(ops.cut_items(), items);
    board.failed_empty_advance = None;
    ops.cancel_with(|| Ok(&board))?;
    assert!(!board.can_move.get());
    assert!(ops.cut_items().is_empty());
    Ok(())
}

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
pub(crate) fn cut_ids(staged: &[Bound], listing: &snapshot::Listing) -> Vec<usize> {
    if staged.is_empty() {
        return Vec::new();
    }
    let versions = staged
        .iter()
        .map(|b| (&b.source, b.version))
        .collect::<HashMap<_, _>>();
    listing
        .items()
        .iter()
        .enumerate()
        .filter_map(|(id, item)| {
            (versions.get(&item.source) == Some(&listing.version(id))).then_some(id)
        })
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

fn effect(memory: HGLOBAL) -> u32 {
    unsafe {
        if GlobalSize(memory) < 4 {
            return 0;
        }
        let p = GlobalLock(memory).cast::<u32>();
        if p.is_null() {
            return 0;
        }
        let value = p.read_unaligned();
        let _ = GlobalUnlock(memory);
        value
    }
}

pub(super) fn preferred(data: &IDataObject) -> AppResult<bool> {
    let fmt = format(CFSTR_PREFERREDDROPEFFECT)?;
    unsafe {
        if data.QueryGetData(&fmt) != S_OK {
            return Ok(false);
        }
        let mut medium = data.GetData(&fmt).map_err(shell::error)?;
        let value = if medium.tymed == fmt.tymed {
            effect(medium.u.hGlobal)
        } else {
            0
        };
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
        self.reconcile_shell_cut(unsafe { GetClipboardSequenceNumber() });
        if let Some(c) = self.clip.owned()
            && unsafe { current_clipboard(c.data.as_raw()) } != S_OK
        {
            c.revoke();
        }
    }

    fn reconcile_shell_cut(&self, sequence: u32) {
        let mut cut = self.shell_cut.borrow_mut();
        if cut
            .as_ref()
            .is_some_and(|mark| mark.sequence.get() != sequence)
        {
            cut.take();
        }
    }

    /// A dispatch is not a file receipt. Never infer which files moved or
    /// replace the Shell's offer. Watch will reconcile actual changes.
    pub(crate) fn observe_shell(
        &self,
        verb: Option<&str>,
        items: &[Bound],
        before: u32,
        dispatched: bool,
    ) {
        if !self.live {
            return;
        }
        self.observe_shell_history(verb, dispatched);
        if matches!(verb, Some("copy" | "cut")) {
            let cut = dispatched && verb == Some("cut");
            let after = unsafe { GetClipboardSequenceNumber() };
            let owner = if cut { local_owner() } else { None };
            self.observe_publication(cut, items, before, after, owner);
        }
    }

    pub(super) fn observe_shell_history(&self, verb: Option<&str>, dispatched: bool) {
        // Do not offer an unrelated app undo while a Shell transfer may
        // still be running. Copy and cut do not change file history.
        if dispatched
            && matches!(
                verb,
                Some("paste" | "pastelink" | "delete" | "undo" | "redo")
            )
        {
            self.clear_history();
        }
    }

    fn observe_publication(
        &self,
        cut: bool,
        items: &[Bound],
        before: u32,
        after: u32,
        owner: Option<HWND>,
    ) {
        self.reconcile_shell_cut(after);
        if before != 0 && after != 0 && before != after {
            if let Some(offer) = self.clip.owned() {
                offer.revoke();
            }
            if cut && !items.is_empty() {
                self.shell_cut.replace(Some(Rc::new(ShellCut {
                    sequence: Cell::new(after),
                    owner,
                    items: items.to_vec(),
                })));
            }
        }
    }

    pub fn cut_items(&self) -> Vec<Bound> {
        if let Some(mark) = self.shell_cut.borrow().as_ref() {
            return mark.items.clone();
        }
        self.clip.cut_items(unique)
    }

    pub fn cancel_cut(&self) -> AppResult<()> {
        self.cancel_with(|| {
            if !self.live {
                return Err("隔离窗口不能接入系统剪贴板".into());
            }
            OpenBoard::open(self.hwnd)
        })
    }

    fn cancel_with<C: LockedClipboard>(
        &self,
        open: impl FnOnce() -> AppResult<C>,
    ) -> AppResult<()> {
        let _running = self.enter()?;
        let pending = self.shell_cut.borrow().clone();
        let Some(mark) = pending else {
            self.clip.cancel_cut();
            return Ok(());
        };
        let owner = mark.owner.ok_or(CUT_CHANGED)?;
        let board = open()?;
        let same = |current: &Rc<ShellCut>| Rc::ptr_eq(&mark, current);
        let ours =
            || board.owner() == Some(owner) && self.shell_cut.borrow().as_ref().is_some_and(same);
        // The lock spans verification and removal. Rendering a delayed
        // format can advance the sequence and reenter the STA. Recheck
        // the lock, publisher and live mark after each provider call.
        if board.sequence() != mark.sequence.get() || !ours() || !board.move_effect()? || !ours() {
            return Err(CUT_CHANGED.into());
        }
        let files = board.files(mark.items.len())?;
        let mut expected = mark
            .items
            .iter()
            .map(|item| &item.source)
            .collect::<HashSet<_>>();
        if files.len() != mark.items.len()
            || !files.iter().all(|path| expected.remove(path))
            || !ours()
        {
            return Err(CUT_CHANGED.into());
        }
        // Keep a retry bound to the fully rendered selection, never to
        // a change made during EmptyClipboard or by a reentrant publisher.
        let rendered = board.sequence();
        if let Err(error) = board.empty() {
            if rendered != 0 && board.sequence() == rendered && ours() {
                mark.sequence.set(rendered);
            }
            return Err(error);
        }
        self.shell_cut.borrow_mut().take_if(|current| same(current));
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
        self.shell_cut.take();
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
