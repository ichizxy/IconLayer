use crate::{
    application::{
        AppResult,
        ports::{ConfigRepository, LoadedConfig},
    },
    domain::organizer::{CURRENT_SCHEMA, Config},
};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
mod checkpoint;
type Publish = fn(&Path, &Path) -> std::io::Result<()>;

/// Single application writer enforced by the process-level instance lock.
/// Save files belong exclusively to this repository; no source file paths are used.
pub struct JsonConfig {
    path: PathBuf,
    checkpoint_publish: Option<Publish>,
}
#[derive(Debug)]
struct UnsupportedSchema(u64);
impl std::fmt::Display for UnsupportedSchema {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "不支持的配置版本 {}；保留文件并拒绝覆盖", self.0)
    }
}
impl std::error::Error for UnsupportedSchema {}
impl JsonConfig {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            checkpoint_publish: None,
        }
    }
    /// Workspace-only migration safeguard; injected publication never replaces.
    pub fn with_desktop_checkpoint(mut self, publish: Publish) -> Self {
        self.checkpoint_publish = Some(publish);
        self
    }
    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name = self.path.as_os_str().to_os_string();
        name.push(suffix);
        PathBuf::from(name)
    }
    fn read(path: &Path) -> AppResult<Config> {
        let file = File::open(path)?;
        if file.metadata()?.len() > 8 * 1024 * 1024 {
            return Err("配置文件超过 8 MiB 限制".into());
        }
        let mut bytes = Vec::new();
        file.take(8 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        let mut value: serde_json::Value = serde_json::from_slice(&bytes)?;
        if let Some(schema) = value.get("schema").and_then(|v| v.as_u64()) {
            if schema != 1 && schema != CURRENT_SCHEMA as u64 {
                return Err(Box::new(UnsupportedSchema(schema)));
            }
            if schema == 1 {
                // v2 adds typed namespace rules/membership. Existing paths, IDs,
                // layouts and rules retain their exact values; new fields default.
                value["schema"] = CURRENT_SCHEMA.into();
            }
        }
        let config: Config = serde_json::from_value(value)?;
        config.validate()?;
        Ok(config)
    }
    fn write_synced(path: &Path, bytes: &[u8]) -> AppResult<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }
}
impl ConfigRepository for JsonConfig {
    fn load(&self) -> AppResult<Option<LoadedConfig>> {
        match Self::read(&self.path) {
            Ok(config) => Ok(Some(LoadedConfig {
                config,
                recovered_backup: false,
            })),
            Err(primary) if primary.is::<UnsupportedSchema>() => Err(primary),
            Err(primary) => match Self::read(&self.sibling(".bak")) {
                Ok(config) => Ok(Some(LoadedConfig {
                    config,
                    recovered_backup: true,
                })),
                Err(_) if !self.path.try_exists()? && !self.sibling(".bak").try_exists()? => {
                    Ok(None)
                }
                Err(backup) => Err(format!("主配置与备份均无法读取：{primary}；{backup}").into()),
            },
        }
    }

    fn save(&self, config: &Config) -> AppResult<()> {
        config.validate()?;
        let bytes = serde_json::to_vec_pretty(config)?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("配置文件超过 8 MiB 限制".into());
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let pending = self.sibling(".pending");
        Self::write_synced(&pending, &bytes)?;
        // Only a successfully parsed/validated primary can replace a good backup.
        let previous = Self::read(&self.path);
        if let Err(error) = &previous {
            if error.is::<UnsupportedSchema>() {
                return Err(error.to_string().into());
            }
        }
        if config
            .presentation
            .values()
            .any(|display| display.desktop.is_some())
        {
            if let Some(publish) = self.checkpoint_publish {
                self.ensure_desktop_checkpoint(config, previous.as_ref().ok(), publish)?;
            }
        }
        if let Ok(previous) = previous {
            let backup_pending = self.sibling(".bak.pending");
            Self::write_synced(&backup_pending, &serde_json::to_vec_pretty(&previous)?)?;
            fs::rename(backup_pending, self.sibling(".bak"))?;
        }
        // Same-directory replacement; no delete-before-rename gap. Pending garbage
        // from an interrupted save is ignored on load. Durability is best effort.
        fs::rename(pending, &self.path)?;
        Ok(())
    }
}
