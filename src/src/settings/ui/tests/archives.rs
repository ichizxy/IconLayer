use super::*;
use crate::settings::{ArchiveDisplay, ArchiveInfo, ArchiveKind, ArchiveScreen, Archives};

#[derive(Default)]
struct Host {
    entries: RefCell<Vec<(usize, ArchiveKind)>>,
    fail: Cell<bool>,
    unreadable: Cell<bool>,
    opened: Cell<usize>,
    loads: RefCell<Vec<String>>,
    deleted: RefCell<Vec<String>>,
}

impl Archives for Host {
    fn list(&self) -> AppResult<Vec<ArchiveInfo>> {
        if self.unreadable.get() {
            return Err("读取错误".into());
        }
        Ok(self
            .entries
            .borrow()
            .iter()
            .copied()
            .rev()
            .map(|(i, kind)| ArchiveInfo {
                id: i.to_string(),
                created: format!("2026-12-20 15:{i:02}:00"),
                icons: 126,
                custom: i,
                panels: 3,
                kind,
                display: (i != 2).then(|| {
                    let mut screens = vec![ArchiveScreen {
                        width: 2560,
                        height: 1440,
                        dpi: if i == 0 { 96 } else { 144 },
                    }];
                    if i == 0 {
                        screens.push(ArchiveScreen {
                            width: 1920,
                            height: 1080,
                            dpi: 120,
                        });
                    }
                    ArchiveDisplay {
                        screens,
                        loose: 24 + i,
                    }
                }),
            })
            .collect())
    }
    fn open_folder(&self) -> AppResult<()> {
        if self.fail.get() {
            return Err("目录不可用".into());
        }
        self.opened.set(self.opened.get() + 1);
        Ok(())
    }
    fn save(&self) -> AppResult<()> {
        if self.fail.get() {
            return Err("写入失败".into());
        }
        let mut entries = self.entries.borrow_mut();
        let next = entries.last().map_or(0, |(i, _)| i + 1);
        entries.push((next, ArchiveKind::Manual));
        Ok(())
    }
    fn load(&self, id: &str) -> AppResult<()> {
        if self.fail.get() {
            return Err("存档损坏".into());
        }
        self.loads.borrow_mut().push(id.into());
        Ok(())
    }
    fn delete(&self, id: &str) -> AppResult<()> {
        if self.fail.get() {
            return Err("文件占用".into());
        }
        let mut entries = self.entries.borrow_mut();
        let index = entries
            .iter()
            .position(|(i, _)| i.to_string() == id)
            .ok_or("无此存档")?;
        entries.remove(index);
        self.deleted.borrow_mut().push(id.into());
        Ok(())
    }
}

#[test]
fn private_archives() -> AppResult<()> {
    private_session(|owner| unsafe {
        for (w, h, dpi) in [(672, 632, 96), (380, 312, 96), (1008, 948, 144)] {
            let host = Host::default();
            let place = Placement::on(dpi, layout::rect(0, 0, w, h), None)?;
            let d = super::super::open_editor(
                owner,
                &Preferences::default(),
                Directory {
                    initial: None,
                    entries: vec![],
                    observed: Default::default(),
                    unknown: Default::default(),
                },
                place,
                true,
            )?;
            d.motion.test_clock(false, true);
            let ctrl = |id| child(d.hwnd, id);
            let name = |id| {
                let mut t = [0; 100];
                let n = GetWindowTextW(ctrl(id), &mut t);
                String::from_utf16_lossy(&t[..n as usize])
            };
            let status = || name(STATUS);
            let bounds = |id| {
                let mut r = RECT::default();
                GetWindowRect(ctrl(id), &mut r).unwrap();
                r
            };
            let key = |key: VIRTUAL_KEY| {
                assert!(d.shortcut(&MSG {
                    hwnd: GetFocus(),
                    message: WM_KEYDOWN,
                    wParam: WPARAM(key.0 as usize),
                    ..Default::default()
                }));
            };
            click(ctrl(BADGES));
            click(ctrl(ARCHIVES));
            assert!(IsWindowVisible(ctrl(SAVE)).as_bool());
            assert!(!IsWindowVisible(ctrl(CREATE_ARCHIVE)).as_bool());
            assert!(!IsWindowVisible(ctrl(OPEN_ARCHIVE_FOLDER)).as_bool());
            assert!(status().contains("未保存"));
            click(ctrl(APPEAR));
            click(ctrl(BADGES));
            click(ctrl(ARCHIVES));
            d.service_archives(&host)?;
            assert!(!IsWindowEnabled(ctrl(LOAD_ARCHIVE)).as_bool());
            assert!(!IsWindowEnabled(ctrl(DELETE_ARCHIVE)).as_bool());
            assert!(status().contains("暂无"));
            assert_eq!(name(OPEN_ARCHIVE_FOLDER), "打开存档位置");
            assert!(bounds(STATUS).right < bounds(OPEN_ARCHIVE_FOLDER).left);
            click(ctrl(OPEN_ARCHIVE_FOLDER));
            d.service_archives(&host)?;
            assert_eq!(host.opened.get(), 1);
            assert!(host.entries.borrow().is_empty() && d.answer.get().is_none());
            host.fail.set(true);
            click(ctrl(OPEN_ARCHIVE_FOLDER));
            d.service_archives(&host)?;
            assert!(status().contains("目录不可用"));
            click(ctrl(CREATE_ARCHIVE));
            d.service_archives(&host)?;
            assert!(status().contains("写入失败"));
            host.fail.set(false);
            let list = ctrl(HISTORY);
            click(ctrl(CREATE_ARCHIVE));
            d.service_archives(&host)?;
            assert!(status().contains("已保存"));
            click(ctrl(DELETE_ARCHIVE));
            click(ctrl(CONFIRM_DELETE));
            d.service_archives(&host)?;
            assert!(status().contains("暂无"));
            assert_eq!(GetFocus(), ctrl(CREATE_ARCHIVE));
            assert!(!IsWindowEnabled(ctrl(DELETE_ARCHIVE)).as_bool());
            assert!(!IsWindowEnabled(ctrl(LOAD_ARCHIVE)).as_bool());
            assert_eq!(host.deleted.take(), ["0"]);

            host.entries
                .replace(vec![(0, ArchiveKind::Recovery), (1, ArchiveKind::Daily)]);
            click(ctrl(CREATE_ARCHIVE));
            d.service_archives(&host)?;
            assert_eq!(send(list, LB_GETCOUNT, 0, 0), 3);
            let text = |i| {
                let len = send(list, LB_GETTEXTLEN, i, 0);
                assert!(len > 0);
                let mut buf = vec![0u16; len as usize + 1];
                assert_eq!(send(list, LB_GETTEXT, i, buf.as_mut_ptr() as isize), len);
                String::from_utf16_lossy(&buf[..len as usize])
            };
            assert!(!text(0).contains("散落") && text(0).contains("手动存档"));
            assert!(text(1).contains("2560×1440  150%") && text(1).contains("散落图标 25"));
            assert!(text(1).contains("每日自动存档"));
            assert!(text(2).contains("加载前备份") && text(2).contains("1920×1080  125%"));
            assert_eq!(name(DELETE_ARCHIVE), "删除");
            assert_eq!(name(CONFIRM_DELETE), "确认删除");
            let _ = SetFocus(Some(list));
            send(list, WM_KEYDOWN, VK_DOWN.0 as usize, 0);
            assert_eq!(send(list, LB_GETCURSEL, 0, 0), 1);
            click(ctrl(OPEN_ARCHIVE_FOLDER));
            d.service_archives(&host)?;
            assert_eq!(host.opened.get(), 2);
            assert_eq!(send(list, LB_GETCURSEL, 0, 0), 1);
            let _ = SetFocus(Some(list));
            assert!(status().contains("1/3"));
            capture(d.hwnd, &format!("archives-{w}"))?;
            key(VK_DELETE);
            assert_eq!(GetFocus(), ctrl(CANCEL));
            assert_eq!(
                GetNextDlgTabItem(d.hwnd, Some(GetFocus()), true).map_err(error)?,
                ctrl(CONFIRM_DELETE)
            );
            assert!(IsWindowVisible(ctrl(CONFIRM_DELETE)).as_bool());
            assert!(!IsWindowVisible(ctrl(OPEN_ARCHIVE_FOLDER)).as_bool());
            assert_eq!(bounds(STATUS).right, bounds(HISTORY).right);
            assert!(!IsWindowVisible(ctrl(DELETE_ARCHIVE)).as_bool());
            assert!(status().contains("2026-12-20 15:01:00") && status().contains("每日自动存档"));
            capture(d.hwnd, &format!("delete-{w}"))?;
            key(VK_ESCAPE);
            d.service_archives(&host)?;
            assert_eq!(GetFocus(), list);
            assert!(bounds(STATUS).right < bounds(OPEN_ARCHIVE_FOLDER).left);
            assert!(host.deleted.borrow().is_empty());

            // LB_SETCURSEL need not send LBN_SELCHANGE; never retarget a prompt.
            click(ctrl(DELETE_ARCHIVE));
            send(list, LB_SETCURSEL, 0, 0);
            click(ctrl(CONFIRM_DELETE));
            d.service_archives(&host)?;
            assert!(host.deleted.borrow().is_empty());
            send(list, LB_SETCURSEL, 1, 0);

            click(ctrl(DELETE_ARCHIVE));
            let _ = SetFocus(Some(list));
            send(list, WM_KEYDOWN, VK_DOWN.0 as usize, 0);
            assert_eq!(send(list, LB_GETCURSEL, 0, 0), 2);
            assert!(!IsWindowVisible(ctrl(CONFIRM_DELETE)).as_bool());
            d.command(CONFIRM_DELETE, BN_CLICKED)?;
            d.service_archives(&host)?;
            assert!(host.deleted.borrow().is_empty());
            send(list, WM_KEYDOWN, VK_UP.0 as usize, 0);
            host.fail.set(true);
            click(ctrl(DELETE_ARCHIVE));
            click(ctrl(CONFIRM_DELETE));
            d.service_archives(&host)?;
            assert!(status().contains("文件占用"));
            assert_eq!(send(list, LB_GETCOUNT, 0, 0), 3);
            assert_eq!(send(list, LB_GETCURSEL, 0, 0), 1);
            assert_eq!(GetFocus(), list);
            host.fail.set(false);
            click(ctrl(DELETE_ARCHIVE));
            click(ctrl(CONFIRM_DELETE));
            d.service_archives(&host)?;
            assert_eq!(*host.deleted.borrow(), ["1"]);
            assert_eq!(send(list, LB_GETCURSEL, 0, 0), 1);
            assert_eq!(send(list, LB_GETCOUNT, 0, 0), 2);
            assert!(text(1).contains("加载前备份"));
            key(VK_RETURN);
            assert!(IsWindowVisible(ctrl(CONFIRM_LOAD)).as_bool());
            capture(d.hwnd, &format!("confirm-{w}"))?;
            click(ctrl(CANCEL));
            assert!(d.answer.get().is_none() && host.loads.borrow().is_empty());
            host.unreadable.set(true);
            send(list, WM_KEYDOWN, VK_UP.0 as usize, 0);
            click(ctrl(DELETE_ARCHIVE));
            click(ctrl(CONFIRM_DELETE));
            d.service_archives(&host)?;
            assert!(status().contains("已删除") && status().contains("读取错误"));
            assert!(!IsWindowEnabled(ctrl(DELETE_ARCHIVE)).as_bool());
            assert!(!IsWindowEnabled(ctrl(LOAD_ARCHIVE)).as_bool());
            assert_eq!(send(list, LB_GETCOUNT, 0, 0), 0);
            host.unreadable.set(false);
            click(ctrl(APPEAR));
            click(ctrl(ARCHIVES));
            d.service_archives(&host)?;
            assert_eq!(send(list, LB_GETCOUNT, 0, 0), 1);
            assert!(status().contains("0/3"));
            host.fail.set(true);
            click(ctrl(LOAD_ARCHIVE));
            click(ctrl(CONFIRM_LOAD));
            d.service_archives(&host)?;
            assert!(status().contains("存档损坏"));
            host.fail.set(false);
            click(ctrl(LOAD_ARCHIVE));
            click(ctrl(CONFIRM_LOAD));
            assert!(d.pump(owner, Some(&host), &mut |_| Ok(()))?.is_none());
            assert_eq!(*host.loads.borrow(), ["0"]);
        }
        Ok(())
    })
}
