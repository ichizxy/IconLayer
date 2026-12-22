//! Resolve storage only for the producers/consumers of generated samples.
//! The desktop and rescue do not use this override.
use crate::{AppResult, fixture::fixed, session::TEST_ROOT, snapshot::Bound};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{ErrorKind, Write},
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
    sync::OnceLock,
};
use windows::Win32::{
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
};

const UNAVAILABLE: &str = "运行目录不可用";
const TEST_ERROR: &str = "ICON_LAYER_TEST_ROOT 不可用";
const UNIT: &str = "unit";

struct Runtime {
    target: PathBuf,
    test: bool,
    fresh: bool,
    _pins: Vec<File>,
}

/// Only personal stores use this root. Explicit check roots stay isolated.
pub(crate) fn local_data() -> AppResult<PathBuf> {
    if cfg!(feature = "portable") {
        return executable_dir();
    }
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, None)
            .map_err(|_| "用户存储不可用")?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(path)
    }
}

fn executable_dir() -> AppResult<PathBuf> {
    let mut path = env::current_exe().map_err(|_| UNAVAILABLE)?;
    path.pop();
    Ok(path)
}

/// Isolated checks supply their own roots and retain the original on-disk
/// fixture format, including when run from a portable distribution.
pub(crate) fn app_folder(root: &Path, portable: &'static str) -> AppResult<&'static str> {
    if cfg!(feature = "portable") && root == executable_dir()? {
        Ok(portable)
    } else {
        Ok("IconLayer")
    }
}

fn cache_root(exe: &Path, receiver: bool) -> AppResult<PathBuf> {
    if cfg!(feature = "portable") && receiver {
        // A shell preview copies its receiver into target/<sample>/.
        // Only accept the exact cache tree. The receiver also checks the
        // original receipt and file identity before writing a response.
        let target = exe.ancestors().nth(2).ok_or(UNAVAILABLE)?;
        let root = target.ancestors().nth(4).ok_or(UNAVAILABLE)?;
        if target
            != root
                .join("cache/runtime")
                .join(env!("CARGO_PKG_VERSION"))
                .join("target")
        {
            return Err(UNAVAILABLE.into());
        }
        return Ok(root.to_owned());
    }
    local_data()
}

// A directory merely named "target" is NOT a project or trial credential.
// The original location is a comparison only. Never open it from a moved exe.
fn project(exe: &Path) -> Option<PathBuf> {
    let original = fixed::target();
    exe.ancestors()
        .skip(1)
        .find(|p| *p == original)
        .map(Path::to_owned)
}

pub(crate) fn project_target() -> AppResult<PathBuf> {
    project(&env::current_exe().map_err(|_| UNAVAILABLE)?)
        .ok_or_else(|| "试验仅限项目构建目录内的冻结程序".into())
}

fn pin(path: &Path) -> AppResult<File> {
    Bound::directory(path)?.lock_directory().map_err(Into::into)
}

fn chain(root: &Path) -> AppResult<Vec<File>> {
    let mut parts = root.components();
    if !matches!(parts.next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        || parts.next() != Some(Component::RootDir)
        || root.file_name().is_none()
        || !parts.all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(UNAVAILABLE.into());
    }
    let mut nodes: Vec<_> = root
        .ancestors()
        .take_while(|p| p.file_name().is_some())
        .collect();
    nodes.reverse();
    nodes.into_iter().map(pin).collect()
}

fn child(path: &Path, pins: &mut Vec<File>, create: bool) -> AppResult<bool> {
    let mut fresh = false;
    if create {
        match fs::create_dir(path) {
            Ok(()) => fresh = true,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
            Err(_) => return Err(UNAVAILABLE.into()),
        }
    }
    pins.push(pin(path)?);
    Ok(fresh)
}

impl Runtime {
    fn explicit(root: &Path, receiver: bool) -> AppResult<Self> {
        let mut pins = chain(root)?;
        pins.push(pin(&root.join("cwd"))?);
        let target = root.join("target");
        let fresh = child(&target, &mut pins, !receiver)?;
        // The launcher reuses one new run across several checks. Do not adopt
        // an unrelated, already populated target or bootstrap it as a receiver.
        let stamp = target.join(".icon-layer-test");
        if fresh {
            File::create_new(&stamp)
                .and_then(|mut f| f.write_all(b"IconLayer test 1"))
                .map_err(|_| TEST_ERROR)?;
        }
        pins.push(fixed::read_lease(&stamp).map_err(|_| TEST_ERROR)?);
        if fs::read(&stamp).map_err(|_| TEST_ERROR)? != b"IconLayer test 1" {
            return Err(TEST_ERROR.into());
        }
        Ok(Self {
            target,
            test: true,
            fresh,
            _pins: pins,
        })
    }

    fn resolve() -> AppResult<Self> {
        let exe = env::current_exe().map_err(|_| UNAVAILABLE)?;
        let receiver = super::receiver::is_receiver(&exe);
        if !cfg!(test)
            && let Some(root) = env::var_os(TEST_ROOT)
        {
            return Self::explicit(Path::new(&root), receiver).map_err(|_| TEST_ERROR.into());
        }
        let (target, pins) = if let Some(path) = project(&exe) {
            let mut pins = chain(&path)?;
            // Keep libtest output separate from published CLI evidence and
            // Cargo artifacts, including in private desktop subprocesses.
            let path = if cfg!(test) {
                let unit = path.join(UNIT);
                child(&unit, &mut pins, true)?;
                unit
            } else {
                path
            };
            (path, pins)
        } else {
            let mut path = cache_root(&exe, receiver)?;
            let mut pins = chain(&path)?;
            let folder = if cfg!(feature = "portable") {
                "cache"
            } else {
                "IconLayer"
            };
            for part in [folder, "runtime", env!("CARGO_PKG_VERSION"), "target"] {
                path.push(part);
                child(&path, &mut pins, !receiver)?;
            }
            (path, pins)
        };
        Ok(Self {
            target,
            test: false,
            fresh: false,
            _pins: pins,
        })
    }
}

fn runtime() -> AppResult<&'static Runtime> {
    static INSTANCE: OnceLock<AppResult<Runtime>> = OnceLock::new();
    INSTANCE
        .get_or_init(Runtime::resolve)
        .as_ref()
        .map_err(Clone::clone)
}

pub(crate) fn target() -> AppResult<PathBuf> {
    Ok(runtime()?.target.clone())
}

pub(super) fn fresh_test_target() -> AppResult<PathBuf> {
    if env::var_os(TEST_ROOT).is_none() {
        return Err("需要新的 ICON_LAYER_TEST_ROOT".into());
    }
    let run = runtime()?;
    if !run.test || !run.fresh {
        return Err("检查必须使用本轮新建的测试目录".into());
    }
    Ok(run.target.clone())
}

pub(crate) fn preview_data() -> AppResult<PathBuf> {
    let run = runtime()?;
    if run.test {
        Ok(run.target.clone())
    } else {
        local_data()
    }
}

// Explicit capture directories still belong to the project target, not
// necessarily to the subdirectory used for automatic test samples.
pub(crate) fn evidence_path(path: &Path) -> AppResult<String> {
    let target = &runtime()?.target;
    let root = if cfg!(test) && target.ends_with(UNIT) {
        target.parent().ok_or(UNAVAILABLE)?
    } else {
        target.as_path()
    };
    let relative = path.strip_prefix(root).map_err(|_| UNAVAILABLE)?;
    if relative
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(format!(
        "target/{}",
        relative.to_string_lossy().replace('\\', "/")
    ))
}

pub(crate) fn evidence(path: &Path) -> String {
    evidence_path(path).unwrap_or_default()
}

#[test]
fn only_the_original_build_tree_qualifies_for_project_studies() {
    let base = fixed::target();
    assert_eq!(
        project(&base.join("rc-1/release/icon-layer.exe")),
        Some(base.clone())
    );
    let moved = base
        .with_file_name("包 空格")
        .join("target/debug/icon-layer.exe");
    assert_eq!(project(&moved), None);
}
