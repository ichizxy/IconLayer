//! Commands queue work for the modal pump. No host reference escapes into HWND state.
use super::super::{ArchiveInfo, Archives};
use super::*;
use windows::Win32::System::SystemServices::SS_NOPREFIX;

enum Request {
    List,
    Save,
    Load(String),
}

pub(super) struct Page {
    original: Preferences,
    rows: RefCell<Vec<ArchiveInfo>>,
    confirm: Cell<bool>,
    request: Cell<Option<Request>>,
}

impl Page {
    pub(super) fn new(current: &Preferences) -> Self {
        Self {
            original: current.clone(),
            rows: Default::default(),
            confirm: Cell::new(false),
            request: Cell::new(None),
        }
    }
}

impl ArchiveInfo {
    pub(super) fn details(&self) -> String {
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
            .chain((HISTORY..=CONFIRM_LOAD).filter(|_| self.archives.is_some()))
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
        for id in [CREATE_ARCHIVE, LOAD_ARCHIVE, CONFIRM_LOAD] {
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
            CONFIRM_LOAD => p.confirm.get(),
            CREATE_ARCHIVE | LOAD_ARCHIVE => !p.confirm.get(),
            _ => true,
        }
    }

    fn status(&self, text: &str) -> AppResult<()> {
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
        p.confirm.set(false);
        if page != ARCHIVES {
            return Ok(());
        }
        if *self.draft.borrow() != p.original {
            return self.status("有未保存的设置。请先保存或取消更改，再打开桌面存档。");
        }
        self.queue(p, Request::List)
    }

    fn confirming(&self, p: &Page, yes: bool, message: &str) -> AppResult<()> {
        p.confirm.set(yes);
        for id in CREATE_ARCHIVE..=CONFIRM_LOAD {
            self.show_control(id);
        }
        self.status(message)?;
        unsafe {
            let _ = SetFocus(Some(child(self.hwnd, if yes { CANCEL } else { HISTORY })));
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
        let selected = || {
            p.rows
                .borrow()
                .get(send(list, LB_GETCURSEL, 0, 0) as usize)
                .cloned()
        };
        match (id, code) {
            (SAVE, BN_CLICKED) => {}
            (CANCEL, BN_CLICKED) if p.confirm.get() => self.confirming(p, false, "")?,
            (HISTORY, LBN_SELCHANGE) => self.confirming(p, false, "")?,
            (CREATE_ARCHIVE, BN_CLICKED) if !p.confirm.get() => self.queue(p, Request::Save)?,
            (LOAD_ARCHIVE, BN_CLICKED) if !p.confirm.get() => {
                if let Some(row) = selected() {
                    self.confirming(
                        p,
                        true,
                        &format!("加载 {}？\r\n当前桌面布局将被替换。", row.created),
                    )?;
                }
            }
            (CONFIRM_LOAD, BN_CLICKED) if p.confirm.get() => {
                if let Some(row) = selected() {
                    self.confirming(p, false, "")?;
                    self.queue(p, Request::Load(row.id))?;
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
        let mut message = "";
        match request {
            Request::Load(id) => {
                return match host.load(&id) {
                    Ok(()) => {
                        self.finish(false);
                        Ok(())
                    }
                    Err(e) => self.status(&format!("加载失败：{e}")),
                };
            }
            Request::Save => match host.save() {
                Ok(()) => message = "存档已保存",
                Err(e) => return self.status(&format!("保存失败：{e}")),
            },
            Request::List => {}
        }
        let list = child(self.hwnd, HISTORY);
        send(list, LB_RESETCONTENT, 0, 0);
        p.rows.borrow_mut().clear();
        unsafe {
            let _ = EnableWindow(child(self.hwnd, LOAD_ARCHIVE), false);
        }
        let rows = match host.list() {
            Ok(rows) => rows,
            Err(e) => return self.status(&format!("{message}  读取存档失败：{e}")),
        };
        if rows.is_empty() {
            return self.status("暂无桌面存档");
        }
        for row in &rows {
            let text = HSTRING::from(format!(
                "{} {} {}",
                row.created,
                if row.backup { "自动备份" } else { "" },
                row.details()
            ));
            if send(list, LB_ADDSTRING, 0, text.as_ptr() as isize) < 0 {
                return Err("无法显示桌面存档".into());
            }
        }
        p.rows.replace(rows);
        send(list, LB_SETCURSEL, 0, 0);
        unsafe {
            let _ = EnableWindow(child(self.hwnd, LOAD_ARCHIVE), true);
        }
        invalidate(list);
        self.status(message)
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
