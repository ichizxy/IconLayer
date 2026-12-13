//! Shell produces the outgoing data object and performs native optimized moves.
//! The callback's receipts alone cannot authorize deleting a source.
use super::source_witness::{EntryWitness, PressWitness};
use super::{Lease, Result, TRANSFER, data};
use crate::desktop::Pidl;
use std::{cell::Cell, ffi::c_void, fmt, io::ErrorKind, path::PathBuf, rc::Rc};
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, E_POINTER, HWND, S_OK,
        },
        System::{Com::*, Ole::*, SystemServices::*},
        UI::Shell::*,
    },
    core::{BOOL, HRESULT, IUnknown, Interface, Ref, implement},
};

#[cfg(test)]
#[path = "source_completion_tests.rs"]
mod source_completion_tests;

pub(super) fn payload(items: &[IShellItem]) -> Result<(IDataObject, DROPEFFECT)> {
    if items.is_empty() || items.len() > 8192 {
        return Err("拖放需要 1–8192 个 Shell 项目".into());
    }
    let mut allowed = TRANSFER;
    let pidls = items
        .iter()
        .map(|item| {
            if !unsafe { item.GetAttributes(SFGAO_FILESYSTEM)? }.contains(SFGAO_FILESYSTEM) {
                // Namespace objects can be linked, but cannot be moved out of
                // their provider or copied as files.
                allowed = DROPEFFECT_LINK;
            }
            Ok(Pidl(unsafe { SHGetIDListFromObject(item)? }))
        })
        .collect::<Result<Vec<_>>>()?;
    let pointers: Vec<_> = pidls.iter().map(|p| p.0.cast_const()).collect();
    let inner = unsafe {
        SHCreateShellItemArrayFromIDLists(&pointers)?.BindToHandler(None, &BHID_DataObject)?
    };
    let receipts = unsafe { SHCreateDataObject(None, None, None)? };
    let [Some(performed), Some(logical), Some(pasted)] = [
        CFSTR_PERFORMEDDROPEFFECT,
        CFSTR_LOGICALPERFORMEDDROPEFFECT,
        CFSTR_PASTESUCCEEDED,
    ]
    .map(data::clipboard_format) else {
        return Err("无法注册 Shell 回执格式".into());
    };
    // Do not set CFSTR_PREFERREDDROPEFFECT. The target chooses the native
    // volume-based default and honours Ctrl, Shift and shortcut intent.
    Ok((
        ReceiptGuard {
            inner,
            receipts,
            formats: [performed, logical, pasted],
        }
        .into(),
        allowed,
    ))
}

struct ActiveSource {
    lease: Lease,
    data_identity: *mut c_void,
}

thread_local! {
    static ACTIVE_SOURCE: std::cell::RefCell<Option<Rc<ActiveSource>>> = const { std::cell::RefCell::new(None) };
}

struct Active;

impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE_SOURCE.replace(None);
    }
}

pub(super) fn origin(lease: &Lease, data: &IDataObject) -> (bool, Option<HWND>) {
    // Do not leave a TLS borrow across QueryInterface on a Shell object.
    let active = ACTIVE_SOURCE.with_borrow(Clone::clone);
    let Some(active) = active else {
        return (false, None);
    };
    let matches = data
        .cast::<IUnknown>()
        .is_ok_and(|identity| identity.as_raw() == active.data_identity);
    if matches && active.lease.valid() {
        (
            active.lease.cookie() == lease.cookie(),
            Some(active.lease.window),
        )
    } else {
        (false, None)
    }
}

/// The displayed Shell object and the file identity seen by the primary layer.
/// A shortcut remains the selected .lnk entry; its target is never resolved.
pub(crate) struct DisplayedSource {
    item: IShellItem,
    file: Option<SourceEntry>,
}

impl DisplayedSource {
    pub(crate) fn new(
        item: IShellItem,
        path: PathBuf,
        expected: Option<PressWitness>,
    ) -> Result<Self> {
        let binding = data::ShellItem::new(item)?;
        if binding.path != path {
            return Err("拖放源的 Shell 路径已变更".into());
        }
        let file = if binding.filesystem {
            let expected =
                expected.ok_or("按下时无法核实文件系统源的身份；未向 Windows 提交拖放")?;
            let present = EntryWitness::read(&path).map_err(|_| source_changed())?;
            if !expected.matches(&present) {
                return Err(source_changed());
            }
            Some(SourceEntry {
                path,
                witness: present,
            })
        } else {
            if expected.is_some() {
                return Err(source_changed());
            }
            None
        };
        Ok(Self {
            item: binding.item,
            file,
        })
    }

    pub(crate) fn still_present(&self) -> bool {
        self.file
            .as_ref()
            .is_none_or(|file| file.state() == SourceState::Original)
    }
    pub(crate) fn layout_witness(&self) -> Option<&organizer::ItemId> {
        self.file.as_ref().map(|row| row.witness.key())
    }

    pub(crate) fn file_still_present(&self) -> bool {
        self.file
            .as_ref()
            .is_some_and(|file| file.state() == SourceState::Original)
    }

    /// A returned local payload must still be the exact Shell source. The
    /// native source's final release check precedes the target callback, so
    /// verify the witnessed directory entry again before the logical commit.
    pub(crate) fn matches_return(&self, item: &data::ShellItem) -> bool {
        let same_shell =
            unsafe { self.item.Compare(&item.item, SICHINT_CANONICAL.0 as u32) } == Ok(0);
        same_shell
            && match &self.file {
                Some(file) => {
                    item.filesystem
                        && item.path == file.path
                        && EntryWitness::read(&file.path)
                            .is_ok_and(|current| current == file.witness)
                }
                None => !item.filesystem,
            }
    }
}

fn source_changed() -> Box<dyn std::error::Error> {
    "拖放源已移走、替换或不可访问；未提交投放".into()
}

/// Run the native drag loop. Call with no window/model borrow or mouse capture.
/// The registration lease invalidates even while the loop dispatches messages.
#[cfg(test)]
pub(crate) fn start_drag(
    lease: &Lease,
    items: &[DisplayedSource],
    allow_release: impl Fn() -> bool + 'static,
) -> Result<DROPEFFECT> {
    start_drag_button(lease, items, false, allow_release, |_| false).map(|end| match end {
        DragEnd::Cancelled => DROPEFFECT_NONE,
        DragEnd::Native(effect) => effect,
    })
}

pub(crate) enum DragEnd {
    Cancelled,
    Native(DROPEFFECT),
}

pub(crate) fn start_drag_button(
    lease: &Lease,
    items: &[DisplayedSource],
    right: bool,
    allow_release: impl Fn() -> bool + 'static,
    use_desktop_cursor: impl Fn(DROPEFFECT) -> bool + 'static,
) -> Result<DragEnd> {
    if !lease.valid() || ACTIVE_SOURCE.with_borrow(Option::is_some) {
        return Ok(DragEnd::Native(DROPEFFECT_NONE));
    }
    let sources = Rc::new(MoveSources(
        items
            .iter()
            .filter_map(|source| source.file.clone())
            .collect(),
    ));
    let (data, allowed) = payload(
        &items
            .iter()
            .map(|item| item.item.clone())
            .collect::<Vec<_>>(),
    )?;
    if !lease.valid() || ACTIVE_SOURCE.with_borrow(Option::is_some) {
        return Ok(DragEnd::Native(DROPEFFECT_NONE));
    }
    if !sources.still_present() {
        return Err(source_changed());
    }
    let identity = data.cast::<IUnknown>()?;
    ACTIVE_SOURCE.replace(Some(Rc::new(ActiveSource {
        lease: lease.clone(),
        data_identity: identity.as_raw(),
    })));
    let _active = Active;
    let changed = Rc::new(Cell::new(false));
    let source: IDropSource = Source {
        lease: lease.clone(),
        sources: sources.clone(),
        changed: changed.clone(),
        button: if right { MK_RBUTTON } else { MK_LBUTTON },
        allow_release: Box::new(allow_release),
        use_desktop_cursor: Box::new(use_desktop_cursor),
    }
    .into();
    let mut immediate = DROPEFFECT_NONE;
    #[cfg(test)]
    let fixture = NATIVE_LOOP.take();
    #[cfg(not(test))]
    let status = unsafe { DoDragDrop(&data, &source, allowed, &mut immediate) };
    #[cfg(test)]
    let status = match fixture {
        Some(drive) => drive(&data, &source, allowed, &mut immediate),
        None => unsafe { DoDragDrop(&data, &source, allowed, &mut immediate) },
    };
    if changed.get() {
        return Err(source_changed());
    }
    if status == DRAGDROP_S_CANCEL {
        return Ok(DragEnd::Cancelled);
    }
    finish_drag(
        status,
        immediate,
        &data,
        allowed,
        allowed.contains(DROPEFFECT_MOVE).then_some(sources),
    )
    .map(DragEnd::Native)
}

/// OLE's successful HRESULT plus the Shell's completed-transfer receipts.
/// CFSTR_PASTESUCCEEDED is for paste, not a drag completion receipt.
fn finish_drag(
    status: HRESULT,
    immediate: DROPEFFECT,
    data: &IDataObject,
    allowed: DROPEFFECT,
    sources: Option<Rc<MoveSources>>,
) -> Result<DROPEFFECT> {
    status.ok()?;
    if status != DRAGDROP_S_DROP {
        return Ok(DROPEFFECT_NONE);
    }
    let logical = data::raw_effect(data, CFSTR_LOGICALPERFORMEDDROPEFFECT);
    let performed = data::raw_effect(data, CFSTR_PERFORMEDDROPEFFECT);
    if let Some(sources) = sources
        && [Some(immediate), performed, logical]
            .into_iter()
            .flatten()
            .any(|effect| effect.contains(DROPEFFECT_MOVE))
    {
        // Microsoft Shell Data Transfer Scenarios distinguishes an
        // unoptimized move (immediate MOVE + performed MOVE) from an
        // optimized operation (immediate NONE/COPY + performed NONE).
        // An IDataObject receipt does not identify a verifiable destination;
        // an unoptimized target cannot authorize source-side deletion.
        if immediate == DROPEFFECT_MOVE && performed == Some(DROPEFFECT_MOVE) {
            return Err(sources.incomplete(
                "目标要求应用删除源文件，但应用未执行删除。请确认目标副本后再处理源文件。",
            ));
        }
        // A native filesystem target on current Windows also emits
        // performed MOVE with an immediate NONE on a target-handled move.
        // Both forms still require the logical receipt and vacant sources.
        let target_handled = matches!(
            (immediate, performed),
            (DROPEFFECT_NONE | DROPEFFECT_COPY, Some(DROPEFFECT_NONE))
                | (DROPEFFECT_NONE, Some(DROPEFFECT_MOVE))
        );
        if !target_handled || logical != Some(DROPEFFECT_MOVE) {
            return Err(sources.incomplete("目标回执不完整或相互冲突。请检查源和目标。"));
        }
        return sources.confirm_vacated();
    }
    // Do not report a target's MOVE or mixed-bit reply for a source that did
    // not offer MOVE. A LINK response can still acknowledge a local layout placement.
    Ok([logical, performed, Some(immediate)]
        .into_iter()
        .flatten()
        .find(|effect| {
            allowed.contains(*effect) && matches!(*effect, DROPEFFECT_COPY | DROPEFFECT_LINK)
        })
        .unwrap_or(DROPEFFECT_NONE))
}

#[derive(Default)]
pub(super) struct MoveSources(Vec<SourceEntry>);

#[derive(Clone)]
struct SourceEntry {
    path: PathBuf,
    witness: EntryWitness,
}

#[derive(PartialEq, Eq)]
enum SourceState {
    Original,
    Vacated,
    Unverified,
}

impl SourceEntry {
    fn state(&self) -> SourceState {
        match EntryWitness::read(&self.path) {
            Err(error) if error.kind() == ErrorKind::NotFound => SourceState::Vacated,
            Ok(witness) if witness == self.witness => SourceState::Original,
            _ => SourceState::Unverified,
        }
    }
}

impl MoveSources {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn for_recycle(items: &[data::ShellItem]) -> Option<Self> {
        let profile = crate::desktop::known_folder_path(&FOLDERID_Profile).ok()?;
        items
            .iter()
            .map(|item| {
                // User’s Files looks like a real directory, but dragging its
                // desktop icon must never recycle the entire profile.
                if !item.filesystem
                    || !item.path.is_absolute()
                    || item.path.parent().is_none()
                    || item
                        .path
                        .as_os_str()
                        .eq_ignore_ascii_case(profile.as_os_str())
                {
                    return None;
                }
                Some(SourceEntry {
                    path: item.path.clone(),
                    witness: EntryWitness::read(&item.path).ok()?,
                })
            })
            .collect::<Option<_>>()
            .map(Self)
    }
    #[cfg(test)]
    fn capture(items: &[IShellItem]) -> Result<Rc<Self>> {
        let paths = items
            .iter()
            .map(|item| -> Result<SourceEntry> {
                let source = data::ShellItem::new(item.clone())?;
                if !source.filesystem {
                    return Err("无法验证拖放源路径".into());
                }
                // Check the selected directory entry, not a shortcut or
                // reparse point's target. No source handles lock a native move.
                Ok(SourceEntry {
                    witness: EntryWitness::read(&source.path)?,
                    path: source.path,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Rc::new(Self(paths)))
    }

    pub(super) fn matches_files(&self, items: &[data::ShellItem]) -> bool {
        items.len() == self.0.len()
            && self.0.iter().zip(items).all(|(w, item)| {
                item.filesystem && item.path == w.path && w.state() == SourceState::Original
            })
    }

    fn still_present(&self) -> bool {
        self.0
            .iter()
            .all(|entry| entry.state() == SourceState::Original)
    }

    fn incomplete(&self, reason: &'static str) -> Box<dyn std::error::Error> {
        let all_originals_present = self
            .0
            .iter()
            .all(|entry| entry.state() == SourceState::Original);
        self.error(reason, all_originals_present)
    }

    fn confirm_vacated(&self) -> Result<DROPEFFECT> {
        let states: Vec<_> = self.0.iter().map(SourceEntry::state).collect();
        if states.iter().all(|state| *state == SourceState::Vacated) {
            Ok(DROPEFFECT_MOVE)
        } else {
            Err(self.error(
                "无法核实所有源项目已迁出原位置。请检查源和目标。",
                states.iter().all(|state| *state == SourceState::Original),
            ))
        }
    }

    fn error(
        &self,
        reason: &'static str,
        all_originals_present: bool,
    ) -> Box<dyn std::error::Error> {
        MoveIncomplete {
            reason,
            all_originals_present,
            sources: self.0.iter().map(|entry| entry.path.clone()).collect(),
        }
        .into()
    }
}

#[derive(Debug)]
pub(crate) struct MoveIncomplete {
    reason: &'static str,
    pub(crate) all_originals_present: bool,
    sources: Vec<PathBuf>,
}

impl fmt::Display for MoveIncomplete {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(output, "未确认移动：{}", self.reason)?;
        let presence = if self.all_originals_present {
            "原件仍在源位置。"
        } else {
            "源位置有变化或无法核实原件。"
        };
        write!(output, "\n{presence}")?;
        for source in self.sources.iter().take(3) {
            write!(output, "\n源：{}", source.display())?;
        }
        if self.sources.len() > 3 {
            write!(output, "\n另有 {} 个源项目", self.sources.len() - 3)?;
        }
        Ok(())
    }
}

impl std::error::Error for MoveIncomplete {}

#[implement(IDropSource)]
struct Source {
    lease: Lease,
    sources: Rc<MoveSources>,
    changed: Rc<Cell<bool>>,
    button: MODIFIERKEYS_FLAGS,
    allow_release: Box<dyn Fn() -> bool>,
    use_desktop_cursor: Box<dyn Fn(DROPEFFECT) -> bool>,
}

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() || !self.lease.valid() {
            DRAGDROP_S_CANCEL
        } else if keys.contains(self.button) {
            S_OK
        } else if !(self.allow_release)() {
            DRAGDROP_S_CANCEL
        } else if self.sources.still_present() {
            DRAGDROP_S_DROP
        } else {
            self.changed.set(true);
            DRAGDROP_S_CANCEL
        }
    }

    fn GiveFeedback(&self, effect: DROPEFFECT) -> HRESULT {
        if (self.use_desktop_cursor)(effect) {
            S_OK
        } else {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }
}

#[implement(IDataObject)]
struct ReceiptGuard {
    inner: IDataObject,
    receipts: IDataObject,
    formats: [u16; 3],
}

impl ReceiptGuard {
    // Only called with the FORMATETC pointer from the COM method's caller.
    fn route(&self, format: *const FORMATETC) -> windows::core::Result<&IDataObject> {
        let format = unsafe { format.as_ref() }.ok_or(E_POINTER)?;
        Ok(if self.formats.contains(&format.cfFormat) {
            &self.receipts
        } else {
            &self.inner
        })
    }
}

impl IDataObject_Impl for ReceiptGuard_Impl {
    fn GetData(&self, format: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        unsafe { self.route(format)?.GetData(format) }
    }

    fn GetDataHere(
        &self,
        format: *const FORMATETC,
        medium: *mut STGMEDIUM,
    ) -> windows::core::Result<()> {
        unsafe { self.route(format)?.GetDataHere(format, medium) }
    }

    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        match self.route(format) {
            Ok(data) => unsafe { data.QueryGetData(format) },
            Err(error) => error.code(),
        }
    }

    fn GetCanonicalFormatEtc(&self, input: *const FORMATETC, output: *mut FORMATETC) -> HRESULT {
        match self.route(input) {
            Ok(data) => unsafe { data.GetCanonicalFormatEtc(input, output) },
            Err(error) => error.code(),
        }
    }

    fn SetData(
        &self,
        format: *const FORMATETC,
        medium: *const STGMEDIUM,
        release: BOOL,
    ) -> windows::core::Result<()> {
        unsafe {
            self.route(format)?
                .SetData(format, medium, release.as_bool())
        }
    }

    fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<IEnumFORMATETC> {
        unsafe { self.inner.EnumFormatEtc(direction) }
    }

    fn DAdvise(
        &self,
        format: *const FORMATETC,
        flags: u32,
        sink: Ref<IAdviseSink>,
    ) -> windows::core::Result<u32> {
        unsafe { self.route(format)?.DAdvise(format, flags, sink.as_ref()) }
    }

    fn DUnadvise(&self, connection: u32) -> windows::core::Result<()> {
        unsafe { self.inner.DUnadvise(connection) }
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        unsafe { self.inner.EnumDAdvise() }
    }
}

#[cfg(test)]
type TestLoop = Box<dyn FnOnce(&IDataObject, &IDropSource, DROPEFFECT, &mut DROPEFFECT) -> HRESULT>;

#[cfg(test)]
thread_local! {
    static NATIVE_LOOP: std::cell::RefCell<Option<TestLoop>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_native_loop<T>(drive: TestLoop, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<TestLoop>);
    impl Drop for Restore {
        fn drop(&mut self) {
            NATIVE_LOOP.replace(self.0.take());
        }
    }
    let _restore = Restore(NATIVE_LOOP.replace(Some(drive)));
    run()
}
