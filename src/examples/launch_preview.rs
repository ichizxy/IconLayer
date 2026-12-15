//! Exercise *real* interactive entry points from a moved candidate, without
//! opening the user's desktop or profile. Run from the repository root:
//!   target\debug\examples\launch_preview.exe rc-preview
//!   target\debug\examples\launch_preview.exe rc-preview --motion
//! Input for this example: target\rc-preview\release\icon-layer.exe
//! The only executable input is a frozen build ID, never a path or a command.
//! GUI builds use explicit preview arguments and the full theme registry.
//! Console builds retain the no-argument preview and legacy comparison.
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
    // The special receipt test binary was never approved for interactive preview.
    require!(
        !id.eq_ignore_ascii_case("rc-20261213-receipt-test"),
        "not a preview candidate"
    );
    let Some(suffix) = id.strip_prefix("rc-") else {
        return Err("expected rc-<id>".into());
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Subsystem {
    Gui,
    Console,
}

// Inspect the pinned bytes, not a file name, the runner's Cargo features or
// the presence of a console helper. Never guess a launch mode on a bad header.
fn subsystem(image: &[u8]) -> Test<Subsystem> {
    require!(image.starts_with(b"MZ"), "missing DOS header");
    let offset = image.get(0x3c..0x40).ok_or("missing PE offset")?;
    let pe = u32::from_le_bytes(offset.try_into()?) as usize;
    let header = image.get(pe..).ok_or("invalid PE offset")?;
    require!(header.starts_with(b"PE\0\0"), "missing PE signature");
    let size = u16::from_le_bytes(
        header
            .get(20..22)
            .ok_or("missing COFF header")?
            .try_into()?,
    );
    let optional = header
        .get(24..24 + usize::from(size))
        .ok_or("invalid optional header")?;
    // PE32 and PE32+ both store Subsystem at optional header offset 68.
    require!(
        matches!(optional, [0x0b, 1 | 2, ..]),
        "unsupported PE format"
    );
    match optional.get(68..70) {
        Some([2, 0]) => Ok(Subsystem::Gui),
        Some([3, 0]) => Ok(Subsystem::Console),
        _ => Err("expected GUI or console subsystem".into()),
    }
}

struct Batch {
    folder: PathBuf,
    exe: PathBuf,
    root: PathBuf,
    subsystem: Subsystem,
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

    fn stage(id: &str) -> Test<Self> {
        let (mut locks, bytes) = Self::image(id)?;
        let subsystem = subsystem(&bytes)?;
        // Use native separators throughout the path passed to CreateProcessW;
        // QueryFullProcessImageNameW returns the native, backslash spelling.
        let mut base = Self::target();
        for part in ["sa-1213", "launch"] {
            base.push(part);
            if !base.try_exists()? {
                fs::create_dir(&base)?;
            }
            locks.push(pin(&base, true)?);
        }
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let name = format!("{id}-{stamp}-{}", std::process::id());
        let folder = base.join(&name);
        let root = folder.join("测试 根");
        for dir in [&folder, &root, &root.join("cwd")] {
            fs::create_dir(dir)?;
            locks.push(pin(dir, true)?);
        }
        let exe = Self::package(&folder.join("搬迁 目录"), &bytes, &mut locks)?;
        println!("evidence=target/sa-1213/launch/{name}/evidence.jsonl");
        Ok(Self {
            folder,
            exe,
            root,
            subsystem,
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
    shell: bool,
    log: &mut File,
) -> Test<(process::Child, HWND, String)> {
    let prefix = if shell { "preview-shell" } else { "preview" };
    let entry = if shell {
        process::Entry::Shell
    } else {
        process::Entry::Preview
    };
    let (child, hwnd) = process::Child::open(batch, desktop, case, entry, log)?;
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

fn sessions(batch: &Batch, log: &mut File) -> Test<()> {
    let mut slots = [None, None];
    let mut views = [None, None];
    let mut retained = set(&[".icon-layer-test", "IconLayer"]);
    for reload in [false, true] {
        for (i, mode) in MODES.into_iter().enumerate() {
            let phase = if reload { "reload" } else { "first" };
            let case = format!("{}-{phase}", mode.scope);
            let shell = mode.scope == "shell-preview";
            let expected = mode.items.len();
            writeln!(
                log,
                r#"{{"case":"{case}","expected_items":{expected},"wheel":{},"expected_exit":0}}"#,
                if reload { 0 } else { mode.delta }
            )?;
            // Reopen only the saved layouts, never the previous session's
            // desktop, input context or automation objects.
            let (dir, view) = process::private(|desktop| {
                let (child, hwnd, dir) = open_preview(batch, desktop, &case, mode, shell, log)?;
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
                Ok((dir, result?))
            })?;
            views[i] = Some(view);
            if shell {
                retained.insert(dir.clone());
                retained.insert(format!(".receipt-{dir}"));
            }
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

fn motion_session(batch: &Batch, desktop: &str, log: &mut File) -> Test<()> {
    let (child, hwnd) =
        process::Child::open(batch, desktop, "motion", process::Entry::Motion, log)?;
    let result = view::switch_designs(&child, hwnd, batch, log);
    child.close(hwnd, log)?;
    result?;
    require!(
        fs::read(batch.folder.join("motion.stdout"))?.is_empty()
            && fs::read(batch.folder.join("motion.stderr"))?.is_empty(),
        "unexpected motion output"
    );
    require!(
        names(batch.exe.parent().unwrap())? == set(&["icon-layer.exe"])
            && names(&batch.root)? == set(&["cwd"])
            && names(&batch.root.join("cwd"))?.is_empty(),
        "motion wrote to package, test root or cwd"
    );
    writeln!(
        log,
        r#"{{"case":"motion","status":"pass","root_unchanged":true,"cwd_empty":true,"package_unchanged":true}}"#
    )?;
    Ok(())
}

fn arguments(mut args: impl Iterator<Item = String>) -> Test<(String, bool)> {
    let id = args.next().ok_or("expected a build id")?;
    let motion = match args.next().as_deref() {
        None => false,
        Some("--motion") => true,
        _ => return Err("expected --motion or no option".into()),
    };
    require!(args.next().is_none(), "too many arguments");
    Ok((id, motion))
}

fn check() -> Test<()> {
    let (id, motion) = arguments(env::args().skip(1))?;
    let batch = Batch::stage(&id)?;
    let mut log = File::create_new(batch.folder.join("evidence.jsonl"))?;
    writeln!(
        log,
        r#"{{"build":"{id}","image":"搬迁 目录/icon-layer.exe","cwd":"测试 根/cwd","scope":"private_non_input","capture":"PrintWindow_client","external_input":false,"os":"{}"}}"#,
        env::consts::OS
    )?;
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)? };
    let result = if motion {
        process::private(|desktop| motion_session(&batch, desktop, &mut log))
    } else {
        sessions(&batch, &mut log)
    };
    match &result {
        Ok(()) if motion => writeln!(log, r#"{{"status":"pass","sessions":1}}"#)?,
        Ok(()) => writeln!(log, r#"{{"status":"pass","sessions":4}}"#)?,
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
fn only_known_pe_subsystems_can_select_a_preview() {
    let mut bytes = [0u8; 256];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3c] = 128;
    let pe = &mut bytes[128..];
    pe[..4].copy_from_slice(b"PE\0\0");
    pe[20] = 70;
    pe[24..26].copy_from_slice(&0x20bu16.to_le_bytes());
    pe[24 + 68] = 2;
    assert_eq!(subsystem(&bytes).unwrap(), Subsystem::Gui);
    bytes[128 + 24 + 68] = 3;
    assert_eq!(subsystem(&bytes).unwrap(), Subsystem::Console);
    for len in 0..128 + 24 + 70 {
        assert!(subsystem(&bytes[..len]).is_err());
    }
    bytes[128 + 24 + 68] = 1;
    assert!(subsystem(&bytes).is_err());
    bytes[0x3c..0x40].fill(255);
    assert!(subsystem(&bytes).is_err());
}

#[test]
fn motion_is_an_exclusive_opt_in() {
    let parse = |args: &[&str]| arguments(args.iter().map(|arg| arg.to_string()));
    assert!(!parse(&["rc-a"]).unwrap().1);
    assert!(parse(&["rc-a", "--motion"]).unwrap().1);
    assert!(parse(&["rc-a", "--preview-shell"]).is_err());
    assert!(parse(&["rc-a", "rc-b"]).is_err());
    assert!(parse(&["rc-a", "--motion", "--motion"]).is_err());
}

#[test]
fn no_paths_or_options() {
    for arg in [
        "p2",
        "rc-20261213-receipt-test",
        "rc-20261213-RECEIPT-test",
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
