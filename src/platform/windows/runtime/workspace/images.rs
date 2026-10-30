use super::*;
pub(super) const READY: u32 = WM_APP + 22;
impl Manager {
    pub(super) fn sync_images(&mut self) -> AppResult<()> {
        let desired = self
            .boxes
            .values()
            .filter_map(|cell| {
                cell.borrow()
                    .app
                    .appearance
                    .background
                    .as_ref()
                    .map(|b| b.asset.clone())
            })
            .collect();
        if self.image_cache.desired(desired) {
            for cell in self.boxes.values() {
                cell.borrow_mut().app.background_image = None;
            }
        }
        self.apply_images();
        self.start_images()
    }
    fn start_images(&mut self) -> AppResult<()> {
        let target = self.image_target.as_ref().ok_or("图片通知尚未初始化")?;
        self.image_cache.start(target.notifier())
    }
    fn apply_images(&mut self) {
        for cell in self.boxes.values() {
            let mut state = cell.borrow_mut();
            let Some(settings) = state.app.appearance.background.as_ref() else {
                continue;
            };
            match self.image_cache.get(&settings.asset) {
                Some(Ok(image)) => {
                    state.app.appearance = crate::domain::background::themed(
                        state.app.appearance.clone(),
                        crate::domain::background::palette(&image.pixels),
                    );
                    state.app.background_image = Some(image.clone());
                }
                Some(Err(error)) => {
                    state.app.background_image = None;
                    state.app.status = format!("背景图片不可用：{error}");
                }
                None => {}
            }
            state.redraw();
        }
    }
    pub(super) fn images_ready(&mut self) {
        if let Some(result) = self.image_cache.complete() {
            if let Err(e) = result {
                self.report(&e);
            }
            self.apply_images();
            if let Err(e) = self.start_images() {
                self.report(&e.to_string());
            }
        }
    }
}
