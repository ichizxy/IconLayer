use super::*;
mod checks;
mod folders;
mod target;
use crate::application::drag_drop::{self as policy, DropIntent, OfferedEffects};
use crate::domain::organizer::GroupKind;
pub(in crate::platform::windows) use checks::probe_transfers;
use std::os::windows::ffi::OsStrExt;
use windows::{
    Win32::{
        Foundation::{E_POINTER, HWND as Window, POINTL},
        System::{Com::IDataObject, Ole::*, SystemServices::*},
        UI::Shell::{BHID_SFUIObject, IShellItem, SHCreateItemFromParsingName},
    },
    core::{PCWSTR, Ref, Result as WinResult, implement},
};

pub(super) struct PendingDrag {
    pub start: (i32, i32),
    pub targets: Vec<ItemTarget>,
    pub click_only: Option<ItemTarget>,
    pub activate: bool,
}

pub(super) fn register(state: &State) -> WinResult<ole::Registration> {
    ole::Registration::new(Window(state.front), |lease| {
        Target {
            state: state.weak.clone(),
            lease,
            session: RefCell::new(None),
        }
        .into()
    })
}

struct DropContext {
    kind: GroupKind,
    port: workspace::Port,
    id: u64,
    before: Option<ItemTarget>,
    folder_before: Option<u64>,
    desktop: Option<(i32, i32)>,
}

struct Session {
    folder: bool,
    folder_ticket: Option<crate::application::folder_drag::FolderTicket>,
    offered: DROPEFFECT,
    accepts_items: bool,
    accepts_paths: bool,
    directory: Option<IDropTarget>,
    saved_status: String,
    feedback: String,
}
#[implement(IDropTarget)]
struct Target {
    lease: ole::RegistrationLease,
    state: Weak<RefCell<State>>,
    session: RefCell<Option<Session>>,
}
impl Target {
    fn context(&self, point: &POINTL) -> Option<DropContext> {
        if !self.lease.valid() {
            return None;
        }
        let cell = self.state.upgrade()?;
        let state = cell.try_borrow().ok()?;
        if !state.shown || !state.owns_surface(state.front) {
            return None;
        }
        let mut local = POINT {
            x: point.x,
            y: point.y,
        };
        // OLE supplies screen coordinates; geometry is shared with normal input.
        unsafe {
            windows_sys::Win32::Graphics::Gdi::ScreenToClient(state.front, &mut local);
        }
        let accept = match state.view.hit(&state.app, local.x, local.y) {
            Hit::Title | Hit::Item(_) | Hit::Folder(_) => true,
            Hit::Resize => state.view.titleless(&state.app),
            Hit::Blank => state.app.capture_desktop_drop || !state.app.layout.pass_blank,
            _ => false,
        };
        accept.then(|| {
            let port = state.workspace.clone()?;
            let folder = state.view.folder_drop_spot(&state.app, local.x, local.y);
            let folder_sort = folder.filter(|f| {
                f.before
                    && port.active_drag().is_none()
                    && port.has_folder_source()
                    && self.session.borrow().as_ref().is_some_and(|s| s.folder)
            });
            Some(DropContext {
                kind: state.group_kind.clone()?,
                port,
                folder_before: folder_sort.map(|f| f.id),
                id: match state.view.hit(&state.app, local.x, local.y) {
                    Hit::Folder(_) if folder_sort.is_some() => state.group_id,
                    Hit::Folder(id) => id,
                    _ => state.group_id,
                },
                before: match state.view.hit(&state.app, local.x, local.y) {
                    Hit::Item(i) => state.app.items.get(i).map(|item| item.target.clone()),
                    _ => None,
                },
                desktop: state
                    .app
                    .presentation
                    .desktop
                    .as_ref()
                    .map(|_| (point.x, point.y)),
            })
        })?
    }
    fn keys(&self, keys: MODIFIERKEYS_FLAGS, point: &POINTL) -> MODIFIERKEYS_FLAGS {
        if let Some(context) = self.context(point) {
            if matches!(context.kind, GroupKind::Directory { .. })
                && context.port.active_drag().is_some()
                && !keys.contains(MK_CONTROL)
                && !keys.contains(MK_SHIFT)
            {
                return keys | MK_SHIFT;
            }
        }
        keys
    }

    fn status(&self, text: &str) {
        if !self.lease.valid() {
            return;
        }
        if let Some(cell) = self.state.upgrade() {
            if let Ok(mut state) = cell.try_borrow_mut() {
                if state.app.status != text {
                    state.app.status = text.into();
                    if let Some(tip) = &mut state.tooltip {
                        tip.clear();
                    }
                    state.redraw();
                }
            }
        }
    }
    fn leave(&self) {
        self.clear_folder_marker();
        let session = self.session.borrow_mut().take();
        if let Some(session) = session {
            if let Some(target) = session.directory {
                unsafe {
                    let _ = target.DragLeave();
                }
            }
            let restore = self
                .state
                .upgrade()
                .and_then(|cell| {
                    cell.try_borrow()
                        .ok()
                        .map(|state| state.app.status == session.feedback)
                })
                .unwrap_or(false);
            if restore {
                self.status(&session.saved_status);
            }
        }
    }
    fn choose(&self, keys: MODIFIERKEYS_FLAGS, point: &POINTL) -> DropIntent {
        let Some(context) = self.context(point) else {
            return DropIntent::Reject;
        };
        let kind = &context.kind;
        let port = &context.port;
        let id = context.id;
        let keys = self.keys(keys, point);
        let session = self.session.borrow();
        let Some(session) = session.as_ref() else {
            return DropIntent::Reject;
        };
        if session.folder {
            return if context.desktop.is_none()
                && matches!(kind, GroupKind::Classification)
                && session.offered.contains(DROPEFFECT_LINK)
                && session
                    .folder_ticket
                    .is_some_and(|ticket| port.folder_can_drop(ticket, id, context.folder_before))
            {
                DropIntent::Map
            } else {
                DropIntent::Reject
            };
        }
        if !session.accepts_items
            || (matches!(kind, GroupKind::Directory { .. }) && !session.accepts_paths)
        {
            return DropIntent::Reject;
        }
        if context.desktop.is_some() || port.internal_drag(id).is_some() {
            if context.desktop.is_some() && port.active_drag().is_none() {
                return DropIntent::Reject;
            }
            return if session.offered.contains(DROPEFFECT_LINK) {
                DropIntent::Map
            } else {
                DropIntent::Reject
            };
        }
        policy::intent(
            kind,
            OfferedEffects {
                copy: session.offered.contains(DROPEFFECT_COPY),
                move_files: session.offered.contains(DROPEFFECT_MOVE),
                link: session.offered.contains(DROPEFFECT_LINK),
            },
            keys.contains(MK_CONTROL),
            keys.contains(MK_SHIFT),
        )
    }
    fn feedback(&self, intent: DropIntent, point: &POINTL) {
        self.folder_marker(intent, point);
        let folder = self.session.borrow().as_ref().is_some_and(|s| s.folder);
        let text = if folder {
            if intent == DropIntent::Map {
                "整理虚拟文件夹 · 不移动文件"
            } else {
                "不能放置虚拟文件夹"
            }
        } else if intent == DropIntent::Reject
            && self
                .session
                .borrow()
                .as_ref()
                .is_some_and(|s| s.accepts_items && !s.accepts_paths)
        {
            "系统项目可拖到分类盒子调整归属；拖出仅提供链接"
        } else {
            intent.label()
        };
        if let Some(session) = self.session.borrow_mut().as_mut() {
            session.feedback = text.into();
        }
        self.status(text);
    }
}
fn effect(intent: DropIntent) -> DROPEFFECT {
    match intent {
        DropIntent::Map => DROPEFFECT_LINK,
        DropIntent::Copy => DROPEFFECT_COPY,
        DropIntent::Move => DROPEFFECT_MOVE,
        DropIntent::Reject => DROPEFFECT_NONE,
    }
}
fn directory_target(root: &std::path::Path) -> WinResult<IDropTarget> {
    let normalized: PathBuf = root.components().collect();
    let path: Vec<_> = normalized
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
        item.BindToHandler(None, &BHID_SFUIObject)
    }
}
