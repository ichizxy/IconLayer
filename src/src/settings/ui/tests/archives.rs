use super::*;
use crate::settings::{ArchiveInfo, Archives};

#[derive(Default)]
struct Host {
    count: Cell<usize>,
    fail: Cell<bool>,
    loads: RefCell<Vec<String>>,
}

impl Archives for Host {
    fn list(&self) -> AppResult<Vec<ArchiveInfo>> {
        Ok((0..self.count.get())
            .rev()
            .map(|i| ArchiveInfo {
                id: i.to_string(),
                created: format!("2026-12-20 15:{i:02}:00"),
                icons: 126,
                custom: i,
                panels: 3,
                backup: i == 0,
            })
            .collect())
    }
    fn save(&self) -> AppResult<()> {
        if self.fail.get() {
            return Err("写入失败".into());
        }
        self.count.set(self.count.get() + 1);
        Ok(())
    }
    fn load(&self, id: &str) -> AppResult<()> {
        if self.fail.get() {
            return Err("存档损坏".into());
        }
        self.loads.borrow_mut().push(id.into());
        Ok(())
    }
}

#[test]
fn private_archives() -> AppResult<()> {
    private_session(|owner| unsafe {
        for (w, h) in [(672, 632), (380, 312)] {
            let host = Host::default();
            let place = Placement::on(96, layout::rect(0, 0, w, h), None)?;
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
            let status = || {
                let mut t = [0; 100];
                let n = GetWindowTextW(ctrl(STATUS), &mut t);
                String::from_utf16_lossy(&t[..n as usize])
            };
            click(ctrl(BADGES));
            click(ctrl(ARCHIVES));
            assert!(IsWindowVisible(ctrl(SAVE)).as_bool());
            assert!(!IsWindowVisible(ctrl(CREATE_ARCHIVE)).as_bool());
            assert!(status().contains("未保存"));
            click(ctrl(APPEAR));
            click(ctrl(BADGES));
            click(ctrl(ARCHIVES));
            d.service_archives(&host)?;
            assert!(!IsWindowEnabled(ctrl(LOAD_ARCHIVE)).as_bool());
            assert!(status().contains("暂无"));
            host.fail.set(true);
            click(ctrl(CREATE_ARCHIVE));
            d.service_archives(&host)?;
            assert!(status().contains("写入失败"));
            host.fail.set(false);
            for _ in 0..2 {
                click(ctrl(CREATE_ARCHIVE));
                d.service_archives(&host)?;
            }
            let list = ctrl(HISTORY);
            assert_eq!(send(list, LB_GETCOUNT, 0, 0), 2);
            let _ = SetFocus(Some(list));
            send(list, WM_KEYDOWN, VK_DOWN.0 as usize, 0);
            assert_eq!(send(list, LB_GETCURSEL, 0, 0), 1);
            capture(d.hwnd, &format!("archives-{w}"))?;
            click(ctrl(LOAD_ARCHIVE));
            assert!(IsWindowVisible(ctrl(CONFIRM_LOAD)).as_bool());
            capture(d.hwnd, &format!("confirm-{w}"))?;
            click(ctrl(CANCEL));
            assert!(d.answer.get().is_none() && host.loads.borrow().is_empty());
            host.fail.set(true);
            click(ctrl(LOAD_ARCHIVE));
            click(ctrl(CONFIRM_LOAD));
            d.service_archives(&host)?;
            assert!(status().contains("存档损坏"));
            host.fail.set(false);
            click(ctrl(LOAD_ARCHIVE));
            click(ctrl(CONFIRM_LOAD));
            assert!(d.pump(owner, Some(&host))?.is_none());
            assert_eq!(*host.loads.borrow(), ["0"]);
        }
        Ok(())
    })
}
