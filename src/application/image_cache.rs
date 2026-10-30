//! One finite batch in flight, shared pixels for all boxes, no idle polling.
use super::{AppResult, background_job::BackgroundJob, images::*};
use crate::domain::background::ImageId;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
type Images = BTreeMap<ImageId, Result<Arc<RasterImage>, String>>;
pub struct ImageCache {
    repository: Arc<dyn ImageRepository>,
    desired: BTreeSet<ImageId>,
    loaded: bool,
    images: Images,
    job: Option<BackgroundJob<(BTreeSet<ImageId>, Images)>>,
}
impl ImageCache {
    pub fn new(repository: Arc<dyn ImageRepository>) -> Self {
        Self {
            repository,
            desired: BTreeSet::new(),
            loaded: true,
            images: BTreeMap::new(),
            job: None,
        }
    }
    pub fn desired(&mut self, ids: BTreeSet<ImageId>) -> bool {
        if self.desired == ids {
            return false;
        }
        self.desired = ids;
        self.images.clear();
        self.loaded = self.desired.is_empty();
        true
    }
    pub fn start(&mut self, notify: impl FnOnce() + Send + 'static) -> AppResult<()> {
        if self.loaded || self.job.is_some() {
            return Ok(());
        }
        let desired = self.desired.clone();
        let repository = self.repository.clone();
        self.job = Some(BackgroundJob::start(
            "background-images",
            move || {
                let mut used = 0;
                let mut images = BTreeMap::new();
                for id in &desired {
                    let image = if used >= CACHE_LIMIT {
                        Err("背景图片已达到 32 MiB 预算".into())
                    } else {
                        repository
                            .load(id)
                            .map_err(|e| e.to_string())
                            .and_then(|image| {
                                image.validate()?;
                                if image.bytes() > CACHE_LIMIT - used {
                                    return Err("背景图片已达到 32 MiB 预算".into());
                                }
                                used += image.bytes();
                                Ok(Arc::new(image))
                            })
                    };
                    images.insert(id.clone(), image);
                }
                Ok((desired, images))
            },
            notify,
        )?);
        Ok(())
    }
    pub fn complete(&mut self) -> Option<Result<(), String>> {
        let result = self.job.as_ref()?.take_result()?;
        self.job.take();
        Some(match result {
            Ok((desired, images)) if desired == self.desired => {
                self.images = images;
                self.loaded = true;
                Ok(())
            }
            Ok(_) => Ok(()),
            Err(e) => {
                self.loaded = true;
                Err(e)
            }
        })
    }
    pub fn get(&self, id: &ImageId) -> Option<&Result<Arc<RasterImage>, String>> {
        self.images.get(id)
    }
    pub fn allocated_bytes(&self) -> usize {
        self.images
            .values()
            .filter_map(|v| v.as_ref().ok())
            .map(|i| i.bytes())
            .sum()
    }
}
