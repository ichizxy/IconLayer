use crate::{
    application::{AppResult, ports::ThemeRepository},
    domain::appearance::Appearance,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
pub const THEME_LIMIT: u64 = 64 * 1024;
pub const IMAGE_THEME_LIMIT: u64 = 16 * 1024 * 1024;
mod image;
const FORMAT: &str = "desktop-organizer-theme";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: String,
    version: u32,
    appearance: Appearance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    image: Option<image::PackedImage>,
}
pub struct LocalThemes {
    publish: fn(&Path, &Path) -> std::io::Result<()>,
    images: Option<Arc<dyn crate::application::images::ImageRepository>>,
}
impl LocalThemes {
    pub fn new(publish: fn(&Path, &Path) -> std::io::Result<()>) -> Self {
        Self {
            publish,
            images: None,
        }
    }
    pub fn with_images(
        mut self,
        images: Arc<dyn crate::application::images::ImageRepository>,
    ) -> Self {
        self.images = Some(images);
        self
    }
}
fn known_fields(value: &serde_json::Value, allowed: &[&str]) -> AppResult<()> {
    let object = value.as_object().ok_or("主题字段需要对象")?;
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err("主题包含当前版本不支持的字段".into());
    }
    Ok(())
}
impl ThemeRepository for LocalThemes {
    fn import(&self, path: &Path) -> AppResult<Appearance> {
        if !path.is_absolute() {
            return Err("主题路径需要绝对路径".into());
        }
        let file = File::open(path)?;
        if file.metadata()?.len() > IMAGE_THEME_LIMIT {
            return Err("主题超过 16 MiB 限制".into());
        }
        let mut data = Vec::new();
        file.take(IMAGE_THEME_LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > IMAGE_THEME_LIMIT {
            return Err("主题读取期间超过 16 MiB 限制".into());
        }
        // Typed validation first rejects array-shaped image payloads without
        // allocating a dynamic JSON node for every attacker-controlled pixel.
        let mut envelope: Envelope = serde_json::from_slice(&data)?;
        let value: serde_json::Value = serde_json::from_slice(&data)?;
        known_fields(&value, &["format", "version", "appearance", "image"])?;
        let appearance = value.get("appearance").ok_or("缺少主题外观")?;
        known_fields(
            appearance,
            &[
                "title",
                "body",
                "title_text",
                "text",
                "accent",
                "title_visible",
                "status_visible",
                "corner_radius",
                "background",
            ],
        )?;
        for field in ["title", "body"] {
            if let Some(fill) = appearance.get(field) {
                known_fields(fill, &["color", "opacity"])?;
            }
        }
        if let Some(background) = appearance.get("background").filter(|v| !v.is_null()) {
            known_fields(background, &["asset", "fit", "opacity", "auto_theme"])?;
        }
        if envelope.format != FORMAT || !(1..=2).contains(&envelope.version) {
            return Err("不支持的主题格式或版本，当前设置未改变".into());
        }
        envelope.appearance.validate()?;
        match (
            envelope.version,
            &mut envelope.appearance.background,
            envelope.image,
        ) {
            (1, None, None) if data.len() as u64 <= THEME_LIMIT => {}
            (2, Some(background), Some(image)) => {
                let image = image.unpack()?;
                background.asset = self
                    .images
                    .as_ref()
                    .ok_or("图片资源服务未接入")?
                    .store(&image)?;
            }
            _ => return Err("主题图片、版本或大小不匹配".into()),
        }
        Ok(envelope.appearance)
    }
    fn export(&self, directory: &Path, appearance: &Appearance) -> AppResult<PathBuf> {
        appearance.validate()?;
        if !directory.is_absolute() {
            return Err("主题导出需要绝对目录".into());
        }
        let image = appearance
            .background
            .as_ref()
            .map(|b| {
                self.images
                    .as_ref()
                    .ok_or("图片资源服务未接入")?
                    .load(&b.asset)
            })
            .transpose()?;
        let image = image.map(image::PackedImage::pack).transpose()?;
        let version = if image.is_some() { 2 } else { 1 };
        let data = serde_json::to_vec_pretty(&Envelope {
            format: FORMAT.into(),
            version,
            appearance: appearance.clone(),
            image,
        })?;
        if data.len() as u64
            > if version == 1 {
                THEME_LIMIT
            } else {
                IMAGE_THEME_LIMIT
            }
        {
            return Err("主题超过对应版本的大小限制".into());
        }
        let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        for serial in 0..1024 {
            let path = directory.join(format!(
                "theme-{time}-{}-{serial}.deskbox-theme",
                std::process::id()
            ));
            let pending = path.with_extension("theme-pending");
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&pending)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            };
            file.write_all(&data)?;
            file.sync_all()?;
            drop(file);
            match (self.publish)(&pending, &path) {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let _ = std::fs::remove_file(&pending);
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err("不能分配唯一主题文件名".into())
    }
}
