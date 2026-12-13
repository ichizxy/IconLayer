//! One level at a time. Menu rows carry the enumerated Shell object, not a
//! command line or a name reconstructed from what the menu displayed.
use crate::{Result, host::Host, shell};
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};
use windows::Win32::{
    Foundation::HWND,
    System::{Com::CoTaskMemFree, SystemServices::SFGAO_FOLDER},
    UI::Shell::{BHID_EnumItems, IEnumShellItems, IShellItem, SIGDN_NORMALDISPLAY},
};

const PAGE: usize = 32;

#[derive(Clone)]
pub(super) enum Target {
    Shell(IShellItem),
    Fixture { root: PathBuf, path: PathBuf },
}

pub(super) struct Child {
    pub(super) name: String,
    pub(super) folder: bool,
    pub(super) target: Target,
}

pub(super) struct Page {
    pub(super) rows: Vec<Child>,
    pub(super) more: bool,
}

impl Target {
    pub(super) fn directory(host: &dyn Host, path: &Path) -> Result<Self> {
        if let Some(root) = host.picker_root() {
            if !fixture_path(root, path)?.is_dir() {
                return Err("此项目不是实际目录".into());
            }
            return Ok(Self::Fixture {
                root: root.to_owned(),
                path: path.to_owned(),
            });
        }
        Ok(Self::Shell(host.transfer_item(path)?))
    }

    pub(super) fn open(&self, host: &dyn Host, hwnd: HWND) -> Result<()> {
        match self {
            Self::Shell(item) => shell::open_default_item(hwnd, item),
            Self::Fixture { path, .. } => host.open(hwnd, std::slice::from_ref(path)),
        }
    }

    pub(super) fn page(&self, index: usize) -> Result<Page> {
        let skip = index.checked_mul(PAGE).ok_or("目录页码无效")?;
        let mut rows = match self {
            Self::Shell(item) => shell_page(item, skip)?,
            Self::Fixture { root, path } => fixture_page(root, path, skip)?,
        };
        let more = rows.len() > PAGE;
        rows.truncate(PAGE);
        rows.sort_by_cached_key(|row| (!row.folder, row.name.to_lowercase()));
        Ok(Page { rows, more })
    }
}

fn shell_page(item: &IShellItem, skip: usize) -> Result<Vec<Child>> {
    unsafe {
        let enumerator: IEnumShellItems = item.BindToHandler(None, &BHID_EnumItems)?;
        if skip > 0 {
            enumerator.Skip(skip.try_into()?)?;
        }
        let mut next: [Option<IShellItem>; PAGE + 1] = std::array::from_fn(|_| None);
        let mut count = 0;
        enumerator.Next(&mut next, Some(&mut count))?;
        next.into_iter()
            .take(count as usize)
            .flatten()
            .map(|item| {
                let text = item.GetDisplayName(SIGDN_NORMALDISPLAY)?;
                let name = text.to_string();
                CoTaskMemFree(Some(text.0.cast()));
                let folder = item
                    .GetAttributes(SFGAO_FOLDER)
                    .is_ok_and(|value| value.contains(SFGAO_FOLDER));
                Ok(Child {
                    name: name?,
                    folder,
                    target: Target::Shell(item),
                })
            })
            .collect()
    }
}

fn fixture_path(root: &Path, path: &Path) -> Result<fs::Metadata> {
    let tail = path.strip_prefix(root)?;
    let mut current = root.to_owned();
    let mut metadata = fs::symlink_metadata(&current)?;
    let safe = |metadata: &fs::Metadata| metadata.file_attributes() & (0x400 | 0x1000) == 0;
    if !safe(&metadata) {
        return Err("夹具目录不能为重解析点或离线文件".into());
    }
    for component in tail.components() {
        let Component::Normal(name) = component else {
            return Err("目录不在夹具范围内".into());
        };
        current.push(name);
        metadata = fs::symlink_metadata(&current)?;
        if !safe(&metadata) {
            return Err("夹具目录不能为重解析点或离线文件".into());
        }
    }
    Ok(metadata)
}

fn fixture_page(root: &Path, path: &Path, skip: usize) -> Result<Vec<Child>> {
    fixture_path(root, path)?;
    Ok(fs::read_dir(path)?
        .filter_map(|next| {
            let row = next.ok()?;
            let entry = row.path();
            let metadata = fixture_path(root, &entry).ok()?;
            let name = row.file_name().to_string_lossy().into_owned();
            Some(Child {
                name,
                folder: metadata.is_dir(),
                target: Target::Fixture {
                    root: root.to_owned(),
                    path: entry,
                },
            })
        })
        .skip(skip)
        .take(PAGE + 1)
        .collect())
}
