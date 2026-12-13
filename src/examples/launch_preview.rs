//! Exercise *real* interactive entry points from a moved candidate, without
//! opening the user's desktop or profile. Run from the repository root:
//!   target\debug\examples\launch_preview.exe p2    (or a verified rc-<id>)
//!   target\debug\examples\launch_preview.exe rc-20261213-a1 --check-shell
//!   target\debug\examples\launch_preview.exe rc-20261213-a1 --upgrade-a2
//! The only executable input is a frozen build ID, never a path or a command.
use std::{
    collections::BTreeSet,
    env,
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{Foundation::HWND, Storage::FileSystem::*, UI::HiDpi::*};

type Test<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type AppResult<T> = Result<T, String>;
#[allow(dead_code)]
#[path = "../src/pixels.rs"]
mod pixels;

macro_rules! require {
    ($ok:expr, $cause:literal) => {
        if !$ok {
            return Err($cause.into());
        }
    };
}

#[path = "launch_preview/process.rs"]
mod process;
#[path = "launch_preview/sta.rs"]
mod sta;
#[path = "launch_preview/upgrade.rs"]
mod upgrade;
#[path = "launch_preview/view.rs"]
mod view;

const PREVIEW: &[&str] = &[
    "资料",
    "年度项目进度与预算汇总报告最终修订版.txt",
    "海岸.png",
    "会议记录.txt",
    "项目",
    "日程.csv",
    "日落.png",
    "设计稿",
    "Readme.md",
    "样本.dat",
    "相册",
    "夏日.png",
];
const SHELL: &[&str] = &[
    "接收器 witness.exe",
    "测试启动.lnk",
    "甲 乙.txt",
    "多选.txt",
    "新建 目录",
];

#[derive(Clone, Copy)]
struct Mode {
    scope: &'static str,
    items: &'static [&'static str],
    delta: i16,
}
const MODES: [Mode; 2] = [
    Mode {
        scope: "preview",
        items: PREVIEW,
        delta: 120,
    },
    Mode {
        scope: "shell-preview",
        items: SHELL,
        delta: -120,
    },
];

fn candidate(id: &str) -> Test<PathBuf> {
    if id == "p2" {
        return Ok("sa-1213/portable/p2/迁移 目录/icon-layer.exe".into());
    }
    let Some(suffix) = id.strip_prefix("rc-") else {
        return Err("expected p2 or rc-<id>".into());
    };
    require!(
        (1..=64).contains(&suffix.len())
            && suffix
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            && !suffix.starts_with('-')
            && !suffix.ends_with('-'),
        "invalid candidate id"
    );
    Ok(Path::new(id).join("release/icon-layer.exe"))
}

// Refuse junctions/symlinks; hold each directory against rename and each
// program against replacement or writes while staging and testing.
fn pin(path: &Path, directory: bool) -> Test<File> {
    let mut opts = File::options();
    opts.read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0);
    if directory {
        opts.access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0);
    } else {
        opts.share_mode(FILE_SHARE_READ.0);
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    require!(
        meta.is_dir() == directory && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        "unexpected path type or reparse point"
    );
    Ok(file)
}

fn chain(path: &Path) -> Test<Vec<File>> {
    require!(path.is_absolute(), "absolute path required");
    let parts: Vec<_> = path
        .ancestors()
        .take_while(|p| p.file_name().is_some())
        .collect();
    parts.into_iter().rev().map(|p| pin(p, true)).collect()
}

struct Batch {
    folder: PathBuf,
    exe: PathBuf,
    root: PathBuf,
    _locks: Vec<File>,
}

impl Batch {
    fn target() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("target")
    }

    fn image(id: &str) -> Test<(Vec<File>, Vec<u8>)> {
        let source = Self::target().join(candidate(id)?);
        let mut locks = chain(source.parent().unwrap())?;
        let mut bytes = vec![];
        let mut file = pin(&source, false)?;
        file.read_to_end(&mut bytes)?;
        locks.push(file);
        // Reject historical images that ignore the explicit root.
        for tag in ["ICON_LAYER_TEST_ROOT", "portable-ready.json"] {
            require!(
                bytes.windows(tag.len()).any(|w| w == tag.as_bytes()),
                "unsupported build"
            );
        }
        Ok((locks, bytes))
    }

    fn package(dir: &Path, bytes: &[u8], locks: &mut Vec<File>) -> Test<PathBuf> {
        fs::create_dir(dir)?;
        locks.push(pin(dir, true)?);
        let exe = dir.join("icon-layer.exe");
        File::create_new(&exe)?.write_all(bytes)?;
        locks.push(pin(&exe, false)?);
        require!(fs::read(&exe)? == bytes, "copy differs from input");
        Ok(exe)
    }

    fn stage(id: &str, group: &str) -> Test<Self> {
        let (mut locks, bytes) = Self::image(id)?;
        // Use native separators throughout the path passed to CreateProcessW;
        // QueryFullProcessImageNameW returns the native, backslash spelling.
        let base = Self::target().join("sa-1213").join(group);
        locks.extend(chain(base.parent().unwrap())?);
        if !base.try_exists()? {
            fs::create_dir(&base)?;
        }
        locks.push(pin(&base, true)?);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let name = format!("{id}-{stamp}-{}", std::process::id());
        let folder = base.join(&name);
        let root = folder.join("测试 根");
        for dir in [&folder, &root, &root.join("cwd")] {
            fs::create_dir(dir)?;
            locks.push(pin(dir, true)?);
        }
        let exe = Self::package(&folder.join("搬迁 目录"), &bytes, &mut locks)?;
        println!("evidence=target/sa-1213/{group}/{name}/evidence.jsonl");
        Ok(Self {
            folder,
            exe,
            root,
            _locks: locks,
        })
    }
}

fn names(dir: &Path) -> Test<BTreeSet<String>> {
    fs::read_dir(dir)?
        .map(|e| {
            let entry = e?;
            require!(
                entry.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
                "unexpected redirected output"
            );
            Ok(entry
                .file_name()
                .into_string()
                .map_err(|_| "invalid filename")?)
        })
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

type Pair = [Vec<u8>; 2];

fn verify_outputs(
    batch: &Batch,
    retained: &BTreeSet<String>,
    saved: &mut [Option<Pair>; 2],
    index: usize,
) -> Test<()> {
    require!(
        names(batch.exe.parent().unwrap())? == set(&["icon-layer.exe"])
            && names(&batch.root)? == set(&["cwd", "target"])
            && names(&batch.root.join("cwd"))?.is_empty(),
        "unexpected program or cwd output"
    );
    let target = batch.root.join("target");
    require!(
        names(&target)? == *retained,
        "fixture cleanup or isolation failed"
    );
    require!(
        fs::read(target.join(".icon-layer-test"))? == b"IconLayer test 1",
        "missing run marker"
    );
    let layouts = target.join("IconLayer/layouts");
    let mut scopes = BTreeSet::new();
    for (i, mode) in MODES.iter().enumerate() {
        if saved[i].is_none() && i != index {
            continue;
        }
        scopes.insert(mode.scope.to_owned());
        let path = layouts.join(mode.scope);
        require!(
            names(&path)? == set(&["layout.lock", "layout-a.bin", "layout-b.bin"]),
            "unexpected layout files"
        );
        let slots = [
            fs::read(path.join("layout-a.bin"))?,
            fs::read(path.join("layout-b.bin"))?,
        ];
        require!(
            slots.iter().all(|v| v.starts_with(b"ILYT")) && slots[0] != slots[1],
            "missing independent layout generations"
        );
        if let Some(old) = &saved[i] {
            require!(old == &slots, "previously saved layout slots changed");
        } else {
            saved[i] = Some(slots)
        }
    }
    require!(names(&layouts)? == scopes, "layout scope leaked");
    Ok(())
}

fn open_preview(
    batch: &Batch,
    desktop: &str,
    case: &str,
    mode: Mode,
    log: &mut File,
) -> Test<(process::Child, HWND, String)> {
    let (entry, prefix) = if mode.scope == "preview" {
        (sta::Entry::Preview, "preview")
    } else {
        (sta::Entry::ShellPreview, "preview-shell")
    };
    let mut child = process::Child::start(batch, desktop, case, entry)?;
    let hwnd = child.preview()?;
    child.identify(hwnd, log)?;
    writeln!(
        log,
        r#"{{"case":"{case}","pid":{},"hwnd":{},"dpi":{},"class":"RustIconLayer.Preview"}}"#,
        child.pid,
        hwnd.0 as usize,
        unsafe { GetDpiForWindow(hwnd) }
    )?;
    let target = batch.root.join("target");
    let prefix = format!("{prefix}-{}-", child.pid);
    let dirs: Vec<_> = names(&target)?
        .into_iter()
        .filter(|n| n.starts_with(&prefix))
        .collect();
    require!(dirs.len() == 1, "expected one fixture for this process");
    let mut expected_files = set(mode.items);
    expected_files.remove("样本.dat");
    require!(
        names(&target.join(&dirs[0]))? == expected_files,
        "wrong fixture contents"
    );
    Ok((child, hwnd, dirs.into_iter().next().unwrap()))
}

fn sessions(batch: &Batch, desktop: &str, log: &mut File) -> Test<()> {
    let mut slots = [None, None];
    let mut views = [None, None];
    let mut retained = set(&[".icon-layer-test", "IconLayer"]);
    for reload in [false, true] {
        for (i, mode) in MODES.into_iter().enumerate() {
            let phase = if reload { "reload" } else { "first" };
            let case = format!("{}-{phase}", mode.scope);
            let shell = i == 1;
            let expected = mode.items.len();
            writeln!(
                log,
                r#"{{"case":"{case}","expected_items":{expected},"wheel":{},"expected_exit":0}}"#,
                if reload { 0 } else { mode.delta }
            )?;
            let (child, hwnd, dir) = open_preview(batch, desktop, &case, mode, log)?;
            if shell {
                retained.insert(dir.clone());
                retained.insert(format!(".receipt-{dir}"));
            }
            let result = view::exercise(
                &child,
                hwnd,
                mode,
                &batch.folder,
                &case,
                views[i].as_ref(),
                log,
            );
            child.close(hwnd, log)?;
            views[i] = Some(result?);
            let stdout = fs::read_to_string(batch.folder.join(format!("{case}.stdout")))?;
            let expected_stdout = if shell {
                format!("Shell fixture: target/{dir}")
            } else {
                String::new()
            };
            require!(
                stdout.trim_end() == expected_stdout
                    && fs::read(batch.folder.join(format!("{case}.stderr")))?.is_empty(),
                "unexpected output or temporary session"
            );
            verify_outputs(batch, &retained, &mut slots, i)?;
            writeln!(
                log,
                r#"{{"case":"{case}","status":"pass","fixture":"测试 根/target/{dir}","layout":"测试 根/target/IconLayer/layouts/{}","reused_slots":{reload},"cwd_empty":true,"package_unchanged":true}}"#,
                mode.scope
            )?;
        }
    }
    Ok(())
}

fn check() -> Test<()> {
    let mut args = env::args().skip(1);
    let id = args.next().ok_or("expected a build id")?;
    let flag = args.next();
    require!(args.next().is_none(), "too many arguments");
    if flag.as_deref() == Some("--upgrade-a2") {
        return upgrade::check(&id);
    }
    let study = sta::Entry::parse(&id, flag.as_deref())?;
    let batch = Batch::stage(&id, "launch")?;
    let mut log = File::create_new(batch.folder.join("evidence.jsonl"))?;
    writeln!(
        log,
        r#"{{"build":"{id}","image":"搬迁 目录/icon-layer.exe","cwd":"测试 根/cwd","scope":"private_non_input","capture":"{}","external_input":false,"os":"{}"}}"#,
        if study.is_some() {
            "own_check_only"
        } else {
            "PrintWindow_client"
        },
        env::consts::OS
    )?;
    let result = process::private(|desktop| match study {
        Some(entry) => entry.run(&batch, desktop, &mut log),
        None => sessions(&batch, desktop, &mut log),
    });
    match &result {
        Ok(()) => writeln!(
            log,
            r#"{{"status":"pass","sessions":{}}}"#,
            if study.is_some() { 1 } else { 4 }
        )?,
        Err(e) => writeln!(log, r#"{{"status":"fail","reason":{:?}}}"#, e.to_string())?,
    }
    result
}

fn main() -> std::process::ExitCode {
    match check() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("preview launch failed: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[test]
fn direct_checks_are_build_scoped() {
    use sta::Entry::*;
    let parse = sta::Entry::parse;
    let receipt = "rc-20261213-receipt-test";
    assert!(parse(receipt, None).is_err());
    assert!(parse("rc-20261213-RECEIPT-test", None).is_err());
    assert!(parse("p2", None).unwrap().is_none());
    assert!(parse("rc-20261213-1", None).unwrap().is_none());
    for (flag, expected) in [
        ("--check-shell", Shell),
        ("--check-drag-drop", Drop),
        ("--check-context-menu", Menu),
        ("--check-cross-screen", Cross),
    ] {
        for id in ["rc-20261213-a1", "rc-20261213-a2"] {
            assert!(parse(id, Some(flag)).unwrap() == Some(expected));
        }
        if expected == Shell {
            assert!(parse(receipt, Some(flag)).unwrap() == Some(Shell));
        } else {
            assert!(parse(receipt, Some(flag)).is_err());
        }
        for id in ["p2", "rc-20261213-1", "rc-20261213-a2/.."] {
            assert!(parse(id, Some(flag)).is_err());
        }
    }
    for bad in [
        "--preview-shell",
        "--check",
        "--restore",
        "--takeover",
        "--check-shell --extra",
        "--check-trial",
    ] {
        for id in ["rc-20261213-a1", "rc-20261213-a2", receipt] {
            assert!(parse(id, Some(bad)).is_err());
        }
    }
}

#[test]
fn no_paths_or_options() {
    for arg in [
        "--preview-shell",
        "..",
        "rc-",
        "rc-../x",
        "rc-a\\x",
        "rc-a b",
        "rc-a:",
        "rc-xyz.exe",
        "p2/..",
    ] {
        assert!(candidate(arg).is_err());
    }
    assert_eq!(
        candidate("rc-20261213-1").unwrap(),
        Path::new("rc-20261213-1/release/icon-layer.exe")
    );
}
