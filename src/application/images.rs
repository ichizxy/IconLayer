use super::{AppResult, background_job::BackgroundJob};
use crate::domain::background::ImageId;
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub const MAX_EDGE: u32 = 1024;
pub const PIXEL_LIMIT: usize = 1024 * 1024;
pub const CACHE_LIMIT: usize = 32 * 1024 * 1024;
pub const SOURCE_LIMIT: u64 = 16 * 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RasterImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}
impl RasterImage {
    pub fn validate(&self) -> Result<(), String> {
        let count = u64::from(self.width) * u64::from(self.height);
        if self.width == 0
            || self.height == 0
            || self.width > MAX_EDGE
            || self.height > MAX_EDGE
            || count > PIXEL_LIMIT as u64
            || count != self.pixels.len() as u64
        {
            return Err("图片尺寸或像素数量无效（最大 1024×1024）".into());
        }
        if self
            .pixels
            .iter()
            .any(|p| [0, 8, 16].iter().any(|s| (p >> s) & 255 > p >> 24))
        {
            return Err("图片不是有效的预乘透明像素".into());
        }
        Ok(())
    }
    pub fn bytes(&self) -> usize {
        self.pixels.len() * 4
    }
}
pub trait ImageDecoder: Send + Sync + 'static {
    fn decode(&self, bytes: &[u8]) -> AppResult<RasterImage>;
}
pub trait ImageRepository: Send + Sync + 'static {
    fn import(&self, path: &Path) -> AppResult<(ImageId, RasterImage)>;
    fn store(&self, image: &RasterImage) -> AppResult<ImageId>;
    fn load(&self, id: &ImageId) -> AppResult<RasterImage>;
}
#[derive(Clone)]
pub struct ImageLibrary {
    pub repository: Arc<dyn ImageRepository>,
    busy: Arc<AtomicBool>,
}
struct Permit(Arc<AtomicBool>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
impl ImageLibrary {
    pub fn new(repository: impl ImageRepository) -> Self {
        Self {
            repository: Arc::new(repository),
            busy: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn import(
        &self,
        path: std::path::PathBuf,
        notify: impl FnOnce() + Send + 'static,
    ) -> AppResult<BackgroundJob<(ImageId, RasterImage)>> {
        self.busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "上一图片任务仍在处理，请稍后重试")?;
        let permit = Permit(self.busy.clone());
        let repository = self.repository.clone();
        BackgroundJob::start(
            "image-import",
            move || {
                let _permit = permit;
                let (id, image) = repository.import(&path).map_err(|e| e.to_string())?;
                image.validate()?;
                Ok((id, image))
            },
            notify,
        )
    }
}
