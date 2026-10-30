//! Disposable real files and shortcut; never uses the user's desktop files.
use super::*;
use std::{fs, path::PathBuf};
pub(super) struct Fixture {
    pub root: PathBuf,
    pub names: BTreeSet<String>,
    pub samples: Vec<(PathBuf, Vec<u8>)>,
    pub excluded: String,
}
fn normalize(path: &Path) -> String {
    path.components()
        .collect::<PathBuf>()
        .to_string_lossy()
        .to_lowercase()
}
impl Fixture {
    pub fn create() -> AppResult<Self> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .join(format!("native-collection-{}-{stamp}", std::process::id()));
        // Establish scoped cleanup before any fixture allocation can fail.
        let mut fixture = Self {
            root,
            names: BTreeSet::new(),
            samples: Vec::new(),
            excluded: String::new(),
        };
        let root = &fixture.root;
        fs::create_dir_all(root.join("first/真实目录"))?;
        fs::create_dir(root.join("second"))?;
        let a = root.join("first/文档.txt");
        let b = root.join("second/另一文件.bin");
        let child = root.join("first/真实目录/child.txt");
        let link = root.join("second/文档快捷方式.lnk");
        fs::write(&a, b"native collection a")?;
        fs::write(&b, b"native collection b")?;
        fs::write(&child, b"real directory child")?;
        unsafe {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let target = crate::platform::windows::wide(
                &a.components().collect::<PathBuf>().to_string_lossy(),
            );
            shell.SetPath(PCWSTR(target.as_ptr()))?;
            let file: IPersistFile = shell.cast()?;
            let value = crate::platform::windows::wide(
                &link.components().collect::<PathBuf>().to_string_lossy(),
            );
            file.Save(PCWSTR(value.as_ptr()), true)?;
        }
        let names = [
            a.clone(),
            b.clone(),
            root.join("first/真实目录"),
            link.clone(),
        ]
        .iter()
        .map(|p| normalize(p))
        .collect();
        let samples = [a.clone(), b, child, link]
            .into_iter()
            .map(|p| {
                let data = fs::read(&p)?;
                Ok((p, data))
            })
            .collect::<AppResult<_>>()?;
        fixture.names = names;
        fixture.samples = samples;
        fixture.excluded = normalize(&a);
        Ok(fixture)
    }
    pub fn unchanged(&self) -> AppResult<bool> {
        for (path, data) in &self.samples {
            if fs::read(path)? != *data {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        if let (Ok(root), Ok(base)) = (self.root.canonicalize(), base.canonicalize()) {
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("native-collection-")
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
