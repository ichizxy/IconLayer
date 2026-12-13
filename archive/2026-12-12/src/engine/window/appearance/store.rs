//! One receipt per asset issued by this layout. Names alone never own files.
use super::{Raster, read_body, suffix};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{GENERIC_READ, HANDLE},
    Storage::FileSystem::*,
};

const MAX_FILE: u64 = 16 * 1024 * 1024;
const RECEIPTS: &str = ".issued-art-v1";
const PINNED_SHARE: u32 = FILE_SHARE_READ.0;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Store {
    root: PathBuf,
    ephemeral: bool,
}

impl Store {
    pub(crate) fn new(layout: Option<&Path>) -> Self {
        let root = layout
            .map(|layout| layout.with_extension("icons"))
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!(
                    "desktop-drawing-art-{}-{}",
                    std::process::id(),
                    sequence()
                ))
            });
        Self {
            root,
            ephemeral: layout.is_none(),
        }
    }

    pub(crate) fn stage(&self, source: &Path, size: i32) -> Result<StagedArt> {
        let format = suffix(source).ok_or("请选择 PNG、JPG、BMP 或 ICO 图像")?;
        if !source.is_absolute() || source.components().any(|part| part == Component::ParentDir) {
            return Err("图标覆盖需要绝对图像路径".into());
        }
        let file = File::open(source).map_err(|e| format!("无法读取选择的图像：{e}"))?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_FILE {
            return Err("图像须是小于 16 MB 的文件".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err("图像超过 16 MB".into());
        }
        let issued = self.root.join(RECEIPTS);
        let _directories = pinned_directories(&issued, true)?;
        let token = PathBuf::from(format!(
            "art-{}-{}.{}",
            sequence(),
            std::process::id(),
            format
        ));
        let path = self.root.join(&token);
        let mut target = create_exclusive(&path)?;
        let asset = FileIdentity::for_file(&target)?;
        let receipt = receipt_path(&issued, &token);
        let mut staged = StagedArt {
            token,
            path,
            receipt,
            asset,
            issuance: None,
            published: false,
        };
        target.write_all(&bytes)?;
        target.sync_all()?;
        drop(target);

        // The decoder opens the path only while the exact file and all its
        // parents are held against rename and deletion.
        let pinned = checked_file(&staged.path, GENERIC_READ.0)?;
        if FileIdentity::for_file(&pinned)? != asset {
            return Err("图标资源在导入时已变化".into());
        }
        read_body(&staged.path, size)?;
        let mut file = create_exclusive(&staged.receipt)?;
        staged.issuance = Some(FileIdentity::for_file(&file)?);
        serde_json::to_writer(&mut file, &Receipt { version: 1, asset })?;
        file.sync_all()?;
        Ok(staged)
    }

    /// Copy only the retained layout tokens. The old directory is opened
    /// read-only and never subjected to receipt cleanup.
    pub(crate) fn import_legacy<'a>(
        &self,
        legacy_layout: &Path,
        paths: impl Iterator<Item = &'a Path>,
    ) -> Result<()> {
        let legacy = legacy_layout.with_extension("icons");
        let Ok(_legacy_dirs) = pinned_directories(&legacy, false) else {
            return Ok(());
        };
        for token in paths {
            if !valid_token(token) {
                continue;
            }
            let Ok(source) = checked_file(&legacy.join(token), GENERIC_READ.0) else {
                continue;
            };
            let mut bytes = Vec::new();
            source.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
            if bytes.is_empty() || bytes.len() as u64 > MAX_FILE {
                continue;
            }
            let issued = self.root.join(RECEIPTS);
            let _target_dirs = pinned_directories(&issued, true)?;
            let path = self.root.join(token);
            let receipt = receipt_path(&issued, token);
            let mut target = match create_exclusive(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            };
            let asset = FileIdentity::for_file(&target)?;
            let mut staged = StagedArt {
                token: token.to_path_buf(),
                path,
                receipt,
                asset,
                issuance: None,
                published: false,
            };
            target.write_all(&bytes)?;
            target.sync_all()?;
            drop(target);
            let mut file = create_exclusive(&staged.receipt)?;
            staged.issuance = Some(FileIdentity::for_file(&file)?);
            serde_json::to_writer(&mut file, &Receipt { version: 1, asset })?;
            file.sync_all()?;
            drop(file);
            staged.publish();
        }
        Ok(())
    }

    pub(crate) fn decode(&self, token: &Path, size: i32) -> Result<Raster> {
        if !valid_token(token) {
            return Err("图标覆盖不是受管理的图像资源".into());
        }
        let _directories = pinned_directories(&self.root, false)?;
        let path = self.root.join(token);
        let _asset = checked_file(&path, GENERIC_READ.0)?;
        // Existing artwork without a receipt remains readable; only cleanup
        // requires a receipt. This keeps older saved overrides usable.
        read_body(&path, size)
    }

    pub(crate) fn sweep_on_open(&self, referenced: impl Fn(&Path) -> bool) {
        if !self.ephemeral {
            self.sweep(referenced);
        }
    }

    fn sweep(&self, referenced: impl Fn(&Path) -> bool) {
        let issued = self.root.join(RECEIPTS);
        let Ok(_directories) = pinned_directories(&issued, false) else {
            return;
        };
        let Ok(files) = fs::read_dir(&issued) else {
            return;
        };
        for file in files.flatten() {
            let filename = file.file_name();
            let Some(token) = filename
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
            else {
                continue;
            };
            let token = Path::new(token);
            if !valid_token(token) || referenced(token) {
                continue;
            }
            let receipt = file.path();
            let Some((asset, issuance)) = read_receipt(&receipt) else {
                continue;
            };
            if delete_owned(&self.root.join(token), asset) {
                let _ = delete_owned(&receipt, issuance);
            }
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if self.ephemeral {
            self.sweep(|_| false);
        }
    }
}

pub(crate) struct StagedArt {
    token: PathBuf,
    path: PathBuf,
    receipt: PathBuf,
    asset: FileIdentity,
    issuance: Option<FileIdentity>,
    published: bool,
}

impl StagedArt {
    pub(crate) fn token(&self) -> PathBuf {
        self.token.clone()
    }
    pub(crate) fn publish(mut self) {
        self.published = true;
    }
}

impl Drop for StagedArt {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        let Some(parent) = self.path.parent() else {
            return;
        };
        let Ok(_directories) = pinned_directories(parent, false) else {
            return;
        };
        if delete_owned(&self.path, self.asset)
            && let (Some(issuance), Some(receipt_dir)) = (self.issuance, self.receipt.parent())
            && let Ok(_issued) = pinned_directories(receipt_dir, false)
        {
            let _ = delete_owned(&self.receipt, issuance);
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct FileIdentity {
    volume: u32,
    index: u64,
    created: u64,
}

impl FileIdentity {
    fn for_file(file: &File) -> Result<Self> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)?;
        }
        let join = |high, low| (u64::from(high) << 32) | u64::from(low);
        let index = join(info.nFileIndexHigh, info.nFileIndexLow);
        if index == 0 || info.nNumberOfLinks != 1 {
            return Err("无法证明图标存储文件的唯一身份".into());
        }
        Ok(Self {
            volume: info.dwVolumeSerialNumber,
            index,
            created: join(
                info.ftCreationTime.dwHighDateTime,
                info.ftCreationTime.dwLowDateTime,
            ),
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    asset: FileIdentity,
}

fn valid_token(token: &Path) -> bool {
    let Some(name) = token.file_name() else {
        return false;
    };
    token == Path::new(name)
        && suffix(token).is_some()
        && token
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.strip_prefix("art-"))
            .and_then(|stem| stem.split_once('-'))
            .is_some_and(|(nonce, pid)| {
                nonce.len() == 28
                    && nonce.bytes().all(|b| b.is_ascii_hexdigit())
                    && !pid.is_empty()
                    && pid.bytes().all(|b| b.is_ascii_digit())
            })
}

fn receipt_path(directory: &Path, token: &Path) -> PathBuf {
    let mut name = token.as_os_str().to_os_string();
    name.push(".json");
    directory.join(name)
}

fn read_receipt(path: &Path) -> Option<(FileIdentity, FileIdentity)> {
    let file = checked_file(path, GENERIC_READ.0).ok()?;
    let identity = FileIdentity::for_file(&file).ok()?;
    let mut bytes = Vec::new();
    file.take(512).read_to_end(&mut bytes).ok()?;
    let receipt: Receipt = serde_json::from_slice(&bytes).ok()?;
    (receipt.version == 1 && bytes.len() < 512).then_some((receipt.asset, identity))
}

fn create_exclusive(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(PINNED_SHARE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .create_new(true)
        .open(path)
}

fn checked_file(path: &Path, access: u32) -> Result<File> {
    let file = OpenOptions::new()
        .access_mode(access)
        .share_mode(PINNED_SHARE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let info = file.metadata()?;
    if !info.is_file() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err("图标存储只接受普通文件".into());
    }
    Ok(file)
}

fn pinned_directories(path: &Path, create: bool) -> Result<Vec<File>> {
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err("图标存储需要绝对目录".into());
    }
    let mut ancestors: Vec<_> = path.ancestors().filter(|part| part.is_absolute()).collect();
    ancestors.reverse();
    let mut held = Vec::with_capacity(ancestors.len());
    for directory in ancestors {
        let open = || {
            OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES.0)
                .share_mode(PINNED_SHARE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
                .open(directory)
        };
        let pin = match open() {
            Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                match fs::create_dir(directory) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error.into()),
                }
                open()?
            }
            result => result?,
        };
        let info = pin.metadata()?;
        if !info.is_dir() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err("图标存储不允许经过重解析目录".into());
        }
        held.push(pin);
    }
    Ok(held)
}

/// Delete the exact open file, not whatever a second pathname lookup finds.
fn delete_owned(path: &Path, expected: FileIdentity) -> bool {
    let Ok(file) = checked_file(path, DELETE.0 | FILE_READ_ATTRIBUTES.0) else {
        return false;
    };
    if FileIdentity::for_file(&file).ok() != Some(expected) {
        return false;
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
        .is_ok()
    }
}

fn sequence() -> String {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros();
    format!(
        "{micros:020x}{:08x}",
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    const ICON: &[u8] = include_bytes!("../../assets/desktop.ico");
    const UNVERIFIED: &str = "art-0123456789abcdef0123456789ab-42.ico";

    fn sandbox() -> Result<PathBuf> {
        let root = std::env::temp_dir().join(format!(
            "art-ownership-{}-{}",
            std::process::id(),
            sequence()
        ));
        fs::create_dir_all(&root)?;
        Ok(root)
    }

    struct Ole;
    impl Ole {
        fn enter() -> Result<Self> {
            unsafe {
                OleInitialize(None)?;
            }
            Ok(Self)
        }
    }
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }

    #[test]
    fn artwork_gc_keeps_unissued_and_replaced_files_and_preserves_referenced_art() -> Result<()> {
        let _ole = Ole::enter()?;
        let root = sandbox()?;
        let source = root.join("fixture.ico");
        fs::write(&source, ICON)?;
        let layout = root.join("layout.json");
        let store = Store::new(Some(&layout));
        fs::create_dir(&store.root)?;
        let original = store.root.join(UNVERIFIED);
        fs::write(&original, ICON)?;
        assert!(valid_token(Path::new(UNVERIFIED)));
        store.sweep_on_open(|_| false);
        assert_eq!(fs::read(&original)?, ICON);
        assert!(
            store
                .decode(Path::new(UNVERIFIED), 48)?
                .alpha_bounds()
                .is_some()
        );

        let abandoned = store.stage(&source, 48)?;
        let uncommitted_path = store.root.join(abandoned.token());
        assert!(uncommitted_path.is_file());
        drop(abandoned);
        assert!(!uncommitted_path.exists());

        let published = store.stage(&source, 48)?;
        let token = published.token();
        published.publish();
        let path = store.root.join(&token);
        assert!(path.is_file());
        drop(store);

        let restarted = Store::new(Some(&layout));
        restarted.sweep_on_open(|name| name == token);
        assert!(path.is_file());
        assert!(restarted.decode(&token, 48)?.alpha_bounds().is_some());
        restarted.sweep_on_open(|_| false);
        assert!(!path.exists());
        assert_eq!(fs::read(&original)?, ICON);

        let published = restarted.stage(&source, 48)?;
        let replacement_token = published.token();
        published.publish();
        let replaced = restarted.root.join(&replacement_token);
        let kept = root.join("owned-original.ico");
        fs::rename(&replaced, &kept)?;
        let unrelated = b"not issued by desktop drawing";
        fs::write(&replaced, unrelated)?;
        restarted.sweep_on_open(|_| false);
        assert_eq!(fs::read(&replaced)?, unrelated);
        assert_eq!(fs::read(&kept)?, ICON);
        assert_eq!(fs::read(&source)?, ICON);
        Ok(())
    }

    #[test]
    fn migration_copies_only_retained_art_and_never_cleans_legacy_store() -> Result<()> {
        let _ole = Ole::enter()?;
        let root = sandbox()?;
        let source = root.join("sample.ico");
        fs::write(&source, ICON)?;
        let legacy_path = root.join("organizer-layout.json");
        let legacy = Store::new(Some(&legacy_path));
        let retained = legacy.stage(&source, 48)?;
        let retained_token = retained.token();
        retained.publish();
        let dropped = legacy.stage(&source, 48)?;
        let dropped_token = dropped.token();
        dropped.publish();

        let store = Store::new(Some(&root.join("desktop-layout.json")));
        store.import_legacy(&legacy_path, std::iter::once(retained_token.as_path()))?;
        assert!(store.decode(&retained_token, 48)?.alpha_bounds().is_some());
        assert!(!store.root.join(&dropped_token).exists());
        store.sweep_on_open(|_| false);
        assert!(!store.root.join(&retained_token).exists());
        for token in [&retained_token, &dropped_token] {
            assert_eq!(fs::read(legacy.root.join(token))?, ICON);
            assert!(receipt_path(&legacy.root.join(RECEIPTS), token).is_file());
        }
        Ok(())
    }

    #[test]
    fn artwork_store_never_crosses_a_junction_for_decode_write_or_gc() -> Result<()> {
        let _ole = Ole::enter()?;
        let root = sandbox()?;
        let source = root.join("sample.ico");
        fs::write(&source, ICON)?;
        let first_layout = root.join("original.json");
        let owned = Store::new(Some(&first_layout));
        let art = owned.stage(&source, 48)?;
        let token = art.token();
        art.publish();
        let receipt = receipt_path(&owned.root.join(RECEIPTS), &token);
        let first_asset = owned.root.join(&token);
        let original_receipt_bytes = fs::read(&receipt)?;

        let second_layout = root.join("linked.json");
        let linked = Store::new(Some(&second_layout));
        if std::os::windows::fs::symlink_dir(&owned.root, &linked.root).is_err() {
            // A junction needs no symlink privilege. Both arguments are
            // ordinary paths we just created for this test, never user input.
            let cmd = PathBuf::from(std::env::var_os("SystemRoot").ok_or("missing SystemRoot")?)
                .join("System32/cmd.exe");
            let status = std::process::Command::new(cmd)
                .args(["/D", "/C", "mklink", "/J"])
                .arg(&linked.root)
                .arg(&owned.root)
                .creation_flags(0x08000000)
                .status()?;
            assert!(
                status.success(),
                "failed to create isolated junction fixture"
            );
        }
        let count = fs::read_dir(&owned.root)?.count();
        assert!(linked.stage(&source, 48).is_err());
        assert!(linked.decode(&token, 48).is_err());
        linked.sweep_on_open(|_| false);
        assert_eq!(fs::read(&first_asset)?, ICON);
        assert_eq!(fs::read(&receipt)?, original_receipt_bytes);
        assert_eq!(fs::read_dir(&owned.root)?.count(), count);
        fs::remove_dir(&linked.root)?; // Removes the junction entry, not its target.
        Ok(())
    }
}
