use super::*;
impl Drop for Feature {
    fn drop(&mut self) {
        self.observer = None;
        self.validation = None;
        self.target = None;
        // Normal exit gives a responsive operation a short chance to finish;
        // the separate guard still owns recovery after a hung call/process exit.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while self.work.is_some() && std::time::Instant::now() < deadline {
            let result = self.work.as_ref().and_then(|(_, job)| job.take_result());
            if let Some(result) = result {
                let (operation, _) = self.work.take().unwrap();
                match (operation, result) {
                    (Operation::Hide(token), Ok(Work::Hidden(icons, original, _)))
                        if self.state.hide_finished(token, Ok(original)) =>
                    {
                        self.icons = Some(icons);
                    }
                    (Operation::Show(token), Ok(Work::Shown)) => {
                        self.state.show_finished(token, true);
                        self.icons = None;
                    }
                    _ => {}
                }
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.work = None;
        self.surfaces = None;
        if let Some(original) = self.state.original() {
            if let Some(icons) = &self.icons {
                if let Ok(mut guard) = icons.try_lock() {
                    if !guard.healthy() {
                        // Arm before the parent can terminate, even if an old
                        // bridge already exhausted its bounded recovery retries.
                        if let Ok(replacement) = (self.factory)(Some(original)) {
                            *guard = replacement;
                        }
                    }
                    if let Err(error) = guard.restore(original) {
                        eprintln!("退出时恢复桌面图标：{error}");
                    }
                }
            }
        }
        self.icons = None;
    }
}
