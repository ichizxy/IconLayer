//! Commands queue work for the modal pump. No host reference escapes into HWND state.
use super::super::{ArchiveDisplay, ArchiveInfo, ArchiveKind, Archives, DAILY_SLOTS};
use super::*;
use windows::Win32::System::SystemServices::SS_NOPREFIX;

pub(super) const ROW_HEIGHT: i32 = 72;

enum Request {
    List,
    OpenFolder,
    Save,
    Confirmed(Action),
}

// Bind the prompt to an archive ID, not a possibly stale list position.
enum Action {
    Load(String),
    Delete { id: String, index: usize },
}

impl Action {
    fn button(&self) -> i32 {
        match self {
            Self::Load(_) => CONFIRM_LOAD,
            Self::Delete { .. } => CONFIRM_DELETE,
        }
    }

    fn id(&self) -> &str {
        match self {
            Self::Load(id) | Self::Delete { id, .. } => id,
        }
    }
}

pub(super) struct Page {
    original: Preferences,
    rows: RefCell<Vec<ArchiveInfo>>,
    confirm: RefCell<Option<Action>>,
    request: Cell<Option<Request>>,
}

impl Page {
    pub(super) fn new(current: &Preferences) -> Self {
        Self {
            original: current.clone(),
            rows: Default::default(),
            confirm: RefCell::new(None),
            request: Cell::new(None),
        }
    }

    fn summary(&self) -> String {
        let rows = self.rows.borrow();
        if rows.is_empty() {
            return "暂无桌面存档".into();
        }
        let daily = rows.iter().filter(|r| r.kind == ArchiveKind::Daily).count();
        format!("每日自动存档  {daily}/{DAILY_SLOTS}")
    }
}

impl ArchiveKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Manual => "手动存档",
            Self::Daily => "每日自动存档",
            Self::Recovery => "加载前备份",
        }
    }
}

impl ArchiveDisplay {
    pub(super) fn description(&self, limit: usize) -> String {
        let mut text = self
            .screens
            .iter()
            .take(limit)
            .map(|screen| {
                let percent = (screen.dpi * 100 + 48) / 96;
                format!("{}×{}  {percent}%", screen.width, screen.height)
            })
            .collect::<Vec<_>>()
            .join("    ·    ");
        if self.screens.len() > limit {
            text.push_str(&format!("    +{} 屏", self.screens.len() - limit));
        }
        text
    }
}

impl ArchiveInfo {
    pub(super) fn details(&self) -> String {
        if let Some(display) = &self.display {
            return format!(
                "散落图标 {}   收纳盒 {}   自定义 {}   可定位 {}",
                display.loose, self.panels, self.custom, self.icons
            );
        }
        format!(
            "图标 {}     自定义 {}     收纳盒 {}",
            self.icons, self.custom, self.panels
        )
    }
}

impl Dialog {
    pub(super) fn last_tab(&self) -> i32 {
        if self.archives.is_some() {
            ARCHIVES
        } else {
            MENUS
        }
    }

    pub(super) fn control_ids(&self) -> impl Iterator<Item = i32> {
        controls()
            .chain(self.archives.is_some().then_some(ARCHIVES))
            .chain((HISTORY..=OPEN_ARCHIVE_FOLDER).filter(|_| self.archives.is_some()))
    }

    pub(super) fn create_archives(&self) -> AppResult<()> {
        self.add(
            WC_LISTBOX,
            HISTORY,
            WS_VSCROLL
                | WS_TABSTOP
                | WS_GROUP
                | WINDOW_STYLE(
                    (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS)
                        as u32,
                ),
        )?;
        self.add(WC_STATIC, STATUS, WINDOW_STYLE(SS_NOPREFIX.0))?;
        for id in [
            OPEN_ARCHIVE_FOLDER,
            CREATE_ARCHIVE,
            DELETE_ARCHIVE,
            LOAD_ARCHIVE,
            CONFIRM_LOAD,
            CONFIRM_DELETE,
        ] {
            self.add(WC_BUTTON, id, WS_TABSTOP | WS_GROUP)?;
        }
        Ok(())
    }

    pub(super) fn archive_visible(&self, id: i32) -> bool {
        let Some(p) = &self.archives else {
            return false;
        };
        if *self.draft.borrow() != p.original {
            return matches!(id, SAVE | STATUS);
        }
        match id {
            SAVE => false,
            CONFIRM_LOAD | CONFIRM_DELETE => p
                .confirm
                .borrow()
                .as_ref()
                .is_some_and(|a| a.button() == id),
            OPEN_ARCHIVE_FOLDER | CREATE_ARCHIVE | LOAD_ARCHIVE | DELETE_ARCHIVE => {
                p.confirm.borrow().is_none()
            }
            _ => true,
        }
    }

    // Confirmations and unsaved-change warnings use the full row, including
    // on a narrow screen where losing a line could hide the consequence.
    pub(super) fn place_archive_status(&self) -> AppResult<()> {
        let layout = self.look.borrow().layout;
        let r = layout.scale(layout.archive_status(self.archive_visible(OPEN_ARCHIVE_FOLDER)));
        unsafe {
            SetWindowPos(
                child(self.hwnd, STATUS),
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        }
        .map_err(error)
    }

    fn status(&self, text: &str) -> AppResult<()> {
        self.place_archive_status()?;
        unsafe { SetWindowTextW(child(self.hwnd, STATUS), &HSTRING::from(text)) }.map_err(error)
    }

    fn queue(&self, p: &Page, action: Request) -> AppResult<()> {
        p.request.set(Some(action));
        unsafe { PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0)) }.map_err(error)
    }

    pub(super) fn archive_page(&self, page: i32) -> AppResult<()> {
        let Some(p) = &self.archives else {
            return Ok(());
        };
        p.confirm.take();
        if page != ARCHIVES {
            return Ok(());
        }
        if *self.draft.borrow() != p.original {
            return self.status("有未保存的设置。请先保存或取消更改，再打开桌面存档。");
        }
        self.queue(p, Request::List)
    }

    fn confirming(&self, p: &Page, action: Option<Action>, message: &str) -> AppResult<()> {
        let focus = if action.is_some() { CANCEL } else { HISTORY };
        p.confirm.replace(action);
        for id in CREATE_ARCHIVE..=OPEN_ARCHIVE_FOLDER {
            self.show_control(id);
        }
        self.status(message)?;
        unsafe {
            let _ = SetFocus(Some(child(self.hwnd, focus)));
        }
        Ok(())
    }

    pub(super) fn archive_command(&self, id: i32, code: u32) -> AppResult<bool> {
        let Some(p) = &self.archives else {
            return Ok(id == ARCHIVES);
        };
        if self.page.get() != ARCHIVES || *self.draft.borrow() != p.original {
            return Ok(false);
        }
        let list = child(self.hwnd, HISTORY);
        let index = send(list, LB_GETCURSEL, 0, 0) as usize;
        let pending = p.confirm.borrow().as_ref().map(Action::button);
        match (id, code) {
            (SAVE, BN_CLICKED) => {}
            (CANCEL, BN_CLICKED) if pending.is_some() => self.confirming(p, None, &p.summary())?,
            (HISTORY, LBN_SELCHANGE) => self.confirming(p, None, &p.summary())?,
            (OPEN_ARCHIVE_FOLDER, BN_CLICKED) if pending.is_none() => {
                self.queue(p, Request::OpenFolder)?
            }
            (CREATE_ARCHIVE, BN_CLICKED) if pending.is_none() => self.queue(p, Request::Save)?,
            (LOAD_ARCHIVE | DELETE_ARCHIVE, BN_CLICKED) if pending.is_none() => {
                let row = p.rows.borrow().get(index).cloned();
                if let Some(row) = row {
                    let target = format!("{} 的{}", row.created, row.kind.label());
                    let (action, message) = if id == DELETE_ARCHIVE {
                        (
                            Action::Delete { id: row.id, index },
                            format!("删除 {target}？\r\n删除后无法恢复。"),
                        )
                    } else {
                        (
                            Action::Load(row.id),
                            format!("加载 {target}？\r\n当前桌面布局将被替换。"),
                        )
                    };
                    self.confirming(p, Some(action), &message)?;
                }
            }
            (CONFIRM_LOAD | CONFIRM_DELETE, BN_CLICKED) if pending == Some(id) => {
                let action = p.confirm.take().unwrap();
                self.confirming(p, None, &p.summary())?;
                if p.rows
                    .borrow()
                    .get(index)
                    .is_some_and(|r| r.id == action.id())
                {
                    self.queue(p, Request::Confirmed(action))?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn service_archives(&self, host: &dyn Archives) -> AppResult<()> {
        let Some(p) = &self.archives else {
            return Ok(());
        };
        let Some(request) = p.request.take() else {
            return Ok(());
        };
        if self.page.get() != ARCHIVES || *self.draft.borrow() != p.original {
            return Ok(());
        }
        let (message, index) = match request {
            Request::OpenFolder => {
                return match host.open_folder() {
                    Ok(()) => self.status(&p.summary()),
                    Err(e) => self.status(&format!("打开存档位置失败：{e}")),
                };
            }
            Request::Confirmed(Action::Load(id)) => {
                return match host.load(&id) {
                    Ok(()) => {
                        self.finish(false);
                        Ok(())
                    }
                    Err(e) => self.status(&format!("加载失败：{e}")),
                };
            }
            Request::Confirmed(Action::Delete { id, index }) => match host.delete(&id) {
                Ok(()) => ("已删除存档", index),
                Err(e) => return self.status(&format!("删除失败：{e}")),
            },
            Request::Save => match host.save() {
                Ok(()) => ("存档已保存", 0),
                Err(e) => return self.status(&format!("保存失败：{e}")),
            },
            Request::List => ("", 0),
        };
        let list = child(self.hwnd, HISTORY);
        send(list, LB_RESETCONTENT, 0, 0);
        p.rows.borrow_mut().clear();
        let enable = |yes| unsafe {
            for id in [LOAD_ARCHIVE, DELETE_ARCHIVE] {
                let _ = EnableWindow(child(self.hwnd, id), yes);
            }
        };
        enable(false);
        let rows = match host.list() {
            Ok(rows) => rows,
            Err(e) => return self.status(&format!("{message}  读取存档失败：{e}")),
        };
        if rows.is_empty() {
            unsafe {
                if GetFocus() == list {
                    let _ = SetFocus(Some(child(self.hwnd, CREATE_ARCHIVE)));
                }
            }
            return self.status(&p.summary());
        }
        for row in &rows {
            let text = HSTRING::from(format!(
                "{} {} {} {}",
                row.created,
                row.kind.label(),
                row.display
                    .as_ref()
                    .map_or_else(String::new, |d| d.description(d.screens.len())),
                row.details()
            ));
            if send(list, LB_ADDSTRING, 0, text.as_ptr() as isize) < 0 {
                return Err("无法显示桌面存档".into());
            }
        }
        let selected = index.min(rows.len() - 1);
        p.rows.replace(rows);
        send(list, LB_SETCURSEL, selected, 0);
        enable(true);
        invalidate(list);
        if message.is_empty() {
            self.status(&p.summary())
        } else {
            self.status(message)
        }
    }

    pub(super) fn paint_archive(&self, draw: &DRAWITEMSTRUCT) -> AppResult<()> {
        if let Some(p) = &self.archives
            && let Some(row) = p.rows.borrow().get(draw.itemID as usize)
        {
            self.look.borrow().archive_row(draw, row)?;
        }
        Ok(())
    }
}
