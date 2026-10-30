//! Owned diagnostic data, retained with the run's evidence instead of touching
//! the mutable checked-in demonstration directory.
use super::*;

pub(in crate::platform::windows::runtime::workspace) struct Fixture {
    pub root: PathBuf,
    files: Vec<(PathBuf, Vec<u8>)>,
}
impl Fixture {
    pub fn create() -> AppResult<Self> {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output/workspace-fixtures");
        std::fs::create_dir_all(&parent)?;
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        // Exclusive creation: never reuse or overwrite another run's data.
        std::fs::create_dir(&root)?;
        std::fs::create_dir(root.join("文件夹"))?;
        let files: Vec<_> = [
            ("计划.txt", "独立原生检查：文件保持原地。\r\n"),
            ("unknown.example", "Unknown type diagnostic fixture\r\n"),
            ("文件夹/内部文件.txt", "目录撤销和恢复的真实内容\r\n"),
        ]
        .into_iter()
        .map(|(name, text)| (root.join(name), text.as_bytes().to_vec()))
        .collect();
        for (path, bytes) in &files {
            std::fs::write(path, bytes)?;
        }
        Ok(Self { root, files })
    }
    pub fn verify(&self) -> AppResult<()> {
        for (path, bytes) in &self.files {
            if std::fs::read(path)? != *bytes {
                return Err(format!("独立夹具内容改变：{}", path.display()).into());
            }
        }
        if std::fs::read_dir(&self.root)?.count() != 3
            || std::fs::read_dir(self.root.join("文件夹"))?.count() != 1
        {
            return Err("独立夹具目录项改变".into());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_is_exclusive_and_detects_real_content_changes() {
        let first = Fixture::create().unwrap();
        let second = Fixture::create().unwrap();
        assert_ne!(first.root, second.root);
        first.verify().unwrap();
        std::fs::write(&first.files[0].0, b"deliberate test mutation").unwrap();
        assert!(first.verify().is_err());
        second.verify().unwrap();
        std::fs::write(&first.files[0].0, &first.files[0].1).unwrap();
        first.verify().unwrap();
    }
}
