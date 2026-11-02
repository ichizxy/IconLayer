use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

impl JsonConfig {
    pub(super) fn ensure_desktop_checkpoint(
        &self,
        initial: &Config,
        previous: Option<&Config>,
        publish: Publish,
    ) -> AppResult<()> {
        let destination = self.sibling(".before-self-draw.json");
        if destination.try_exists()? {
            Self::read(&destination)
                .map_err(|error| format!("迁移还原点无效，已保留且停止保存：{error}"))?;
            return Ok(());
        }
        let fallback;
        let baseline = if let Some(previous) = previous {
            previous
        } else if self.sibling(".bak").try_exists()? {
            fallback = Self::read(&self.sibling(".bak"))?;
            &fallback
        } else if self.path.try_exists()? {
            return Err("没有可验证的迁移前配置，未覆盖主配置".into());
        } else {
            // New workspace: there is no older on-disk state to preserve.
            initial
        };
        let bytes = serde_json::to_vec_pretty(baseline)?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("迁移还原点超过 8 MiB".into());
        }
        for _ in 0..1024 {
            let pending = self.sibling(&format!(
                ".before-self-draw.pending-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&pending)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            };
            let result = (|| -> AppResult<()> {
                file.write_all(&bytes)?;
                file.sync_all()?;
                drop(file);
                match publish(&pending, &destination) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        Self::read(&destination)?;
                        Ok(())
                    }
                    Err(error) => Err(error.into()),
                }
            })();
            // Only this call's exclusively created pending file is removed.
            let _ = fs::remove_file(&pending);
            return result;
        }
        Err("无法创建独占迁移还原点临时文件".into())
    }
}
