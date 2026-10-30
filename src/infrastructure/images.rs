//! Only normalized, bounded pixel resources are persisted. Original files are
//! read once and never changed; IDs cannot escape this library directory.
use crate::{
    application::{AppResult, images::*},
    domain::background::ImageId,
};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
pub struct LocalImages {
    directory: PathBuf,
    decoder: Box<dyn ImageDecoder>,
    publish: fn(&Path, &Path) -> std::io::Result<()>,
    writer: std::sync::Mutex<()>,
}
const LIBRARY_LIMIT: u64 = 256 * 1024 * 1024;
impl LocalImages {
    pub fn new(
        directory: PathBuf,
        decoder: impl ImageDecoder,
        publish: fn(&Path, &Path) -> std::io::Result<()>,
    ) -> Self {
        Self {
            directory,
            decoder: Box::new(decoder),
            publish,
            writer: std::sync::Mutex::new(()),
        }
    }
}
impl ImageRepository for LocalImages {
    fn import(&self, path: &Path) -> AppResult<(ImageId, RasterImage)> {
        if !path.is_absolute() {
            return Err("图片路径需要绝对路径".into());
        }
        let file = File::open(path)?;
        if file.metadata()?.len() > SOURCE_LIMIT {
            return Err("原图片超过 16 MiB 限制".into());
        }
        let mut bytes = Vec::new();
        file.take(SOURCE_LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > SOURCE_LIMIT {
            return Err("图片读取期间超过大小限制".into());
        }
        let image = self.decoder.decode(&bytes)?;
        image.validate()?;
        let id = self.store(&image)?;
        Ok((id, image))
    }
    fn store(&self, image: &RasterImage) -> AppResult<ImageId> {
        image.validate()?;
        let _writer = self.writer.lock().map_err(|_| "图片库写入锁异常")?;
        std::fs::create_dir_all(&self.directory)?;
        let mut bytes = 0u64;
        let mut entries = 0;
        for entry in std::fs::read_dir(&self.directory)? {
            let entry = entry?;
            entries += 1;
            if entries > 4096 {
                return Err("图片库条目过多，请保留备份并检查资源目录".into());
            }
            if entry.file_type()?.is_file() {
                bytes = bytes.saturating_add(entry.metadata()?.len());
            }
            if bytes.saturating_add(image.bytes() as u64 + 16) > LIBRARY_LIMIT {
                return Err("图片库超过 256 MiB 预算；已保留现有资源，请检查备份和资源目录".into());
            }
        }
        static SERIAL: AtomicU32 = AtomicU32::new(0);
        for _ in 0..128 {
            let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let id = ImageId::try_from(format!(
                "{time:032x}{:08x}{:08x}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ))?;
            let path = self.directory.join(format!("{}.dbimg", id.key()));
            let pending = path.with_extension("pending");
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&pending)
            {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            };
            file.write_all(b"DBIMG001")?;
            file.write_all(&image.width.to_le_bytes())?;
            file.write_all(&image.height.to_le_bytes())?;
            // One bounded buffer/write, not a syscall per pixel.
            let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            match (self.publish)(&pending, &path) {
                Ok(()) => return Ok(id),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let _ = std::fs::remove_file(&pending);
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err("无法分配图片资源名称".into())
    }
    fn load(&self, id: &ImageId) -> AppResult<RasterImage> {
        let file = File::open(self.directory.join(format!("{}.dbimg", id.key())))?;
        let limit = (PIXEL_LIMIT * 4 + 16) as u64;
        if file.metadata()?.len() > limit {
            return Err("图片资源超过限制".into());
        }
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() < 16
            || bytes.len() as u64 > limit
            || &bytes[..8] != b"DBIMG001"
            || (bytes.len() - 16) % 4 != 0
        {
            return Err("图片资源损坏".into());
        }
        let image = RasterImage {
            width: u32::from_le_bytes(bytes[8..12].try_into()?),
            height: u32::from_le_bytes(bytes[12..16].try_into()?),
            pixels: bytes[16..]
                .chunks_exact(4)
                .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
                .collect(),
        };
        image.validate()?;
        Ok(image)
    }
}
