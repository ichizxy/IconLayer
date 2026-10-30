use crate::{
    application::{AppResult, ports::BackupRepository},
    domain::organizer::Config,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: u64 = 8 * 1024 * 1024;
const FORMAT: &str = "desktop-organizer-backup";
#[derive(Serialize, Deserialize)]
struct Envelope {
    format: String,
    version: u32,
    created_ms: u64,
    config: Config,
}

pub struct LocalBackups {
    directory: PathBuf,
    publish: fn(&Path, &Path) -> std::io::Result<()>,
}
impl LocalBackups {
    pub fn new(directory: PathBuf, publish: fn(&Path, &Path) -> std::io::Result<()>) -> Self {
        Self { directory, publish }
    }
}
impl BackupRepository for LocalBackups {
    fn create(&self, config: &Config) -> AppResult<PathBuf> {
        config.validate()?;
        let milliseconds =
            u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
        let data = serde_json::to_vec_pretty(&Envelope {
            format: FORMAT.into(),
            version: 1,
            created_ms: milliseconds,
            config: config.clone(),
        })?;
        if data.len() as u64 > LIMIT {
            return Err("备份超过 8 MiB 限制".into());
        }
        fs::create_dir_all(&self.directory)?;
        for serial in 0..1024 {
            let path = self.directory.join(format!(
                "backup-{milliseconds}-{}-{serial}.json",
                std::process::id()
            ));
            let pending = path.with_extension("pending");
            // create_new protects existing backups, including unfinished files
            // left after a previous crash. Nothing is truncated or overwritten.
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&pending)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            };
            let write = (|| -> AppResult<()> {
                file.write_all(&data)?;
                file.sync_all()?;
                drop(file);
                (self.publish)(&pending, &path)?;
                Ok(())
            })();
            if let Err(error) = write {
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists)
                {
                    let _ = fs::remove_file(&pending);
                    continue;
                }
                return Err(error);
            }
            return Ok(path);
        }
        Err("无法分配唯一备份名称".into())
    }
    fn read(&self, path: &Path) -> AppResult<Config> {
        let file = File::open(path)?;
        if file.metadata()?.len() > LIMIT {
            return Err("备份超过 8 MiB 限制".into());
        }
        let mut data = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > LIMIT {
            return Err("备份读取期间超过 8 MiB 限制".into());
        }
        let envelope: Envelope = serde_json::from_slice(&data)?;
        if envelope.format != FORMAT || envelope.version != 1 {
            return Err("不支持的备份格式或版本；当前配置未改变".into());
        }
        envelope.config.validate()?;
        Ok(envelope.config)
    }
}
