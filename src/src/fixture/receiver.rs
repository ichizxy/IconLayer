//! An isolated, noninteractive Shell recipient. Never treat a dropped path
//! as an option or open it: the witness only records its own argv and cwd.
use crate::{
    AppResult,
    fixture::fixed,
    snapshot::{self, Bound},
};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{self, Write},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

pub(super) const EXE: &str = "接收器 witness.exe";
const REPORT: &str = "received.utf16";

pub(super) fn is_receiver(exe: &Path) -> bool {
    exe.file_name() == Some(OsStr::new(EXE))
}

fn isolated(dir: &Path) -> bool {
    let Ok(target) = super::target() else {
        return false;
    };
    dir.parent() == Some(target.as_path())
        && dir.file_name().and_then(OsStr::to_str).is_some_and(|s| {
            ["ole-", "shell-", "preview-shell-"].iter().any(|prefix| {
                s.strip_prefix(prefix).is_some_and(|suffix| {
                    suffix
                        .split('-')
                        .all(|part| !part.is_empty() && part.bytes().all(|ch| ch.is_ascii_digit()))
                })
            })
        })
        && dir.canonicalize().is_ok_and(|path| {
            target
                .canonicalize()
                .is_ok_and(|parent| path.parent() == Some(&parent))
        })
}

// The shape of a folder alone cannot distinguish an issued witness from a
// stray copy. Keep its seal outside the sample listing and bind the file ID.
fn seal(dir: &Path, exe: &Path, issue: bool) -> AppResult<File> {
    let name = dir
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or("夹具名称无效")?;
    let path = super::target()?.join(format!(".receipt-{name}"));
    let key = snapshot::stamp(exe.as_os_str())
        .filter(|s| s.local() && !s.is_directory())
        .ok_or("接收器映像无效")?
        .recovery_identity();
    if issue {
        File::create_new(&path)
            .and_then(|mut f| f.write_all(key.as_bytes()))
            .map_err(|_| "无法登记接收器")?;
    }
    let lease = fixed::read_lease(&path).map_err(|_| "接收器未登记")?;
    if fs::read(&path).map_err(|_| "接收器登记不可用")? != key.as_bytes() {
        return Err("接收器副本与登记不符".into());
    }
    Ok(lease)
}

pub fn receipt(dir: &Path) -> AppResult<(PathBuf, PathBuf)> {
    let exe = dir.join(EXE);
    let report = dir.join(REPORT);
    if !isolated(dir) || report.exists() {
        return Err("非空或非隔离的接收目录".into());
    }
    let copy = || -> io::Result<()> {
        let mut from = File::open(env::current_exe()?)?;
        io::copy(&mut from, &mut File::create_new(&exe)?)?;
        Ok(())
    };
    copy().map_err(|e| e.to_string())?;
    let _pin = fixed::read_lease(&exe).map_err(|_| "无法锁定接收器")?;
    seal(dir, &exe, true)?;
    Ok((exe, report))
}

pub fn receive(args: &[OsString]) -> AppResult<bool> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    if !is_receiver(&exe) {
        return Ok(false);
    }
    let dir = exe.parent().ok_or("缺少接收目录")?;
    super::target()?;
    if !isolated(dir) {
        return Err("接收器必须在一次性夹具目录内运行".into());
    }
    let _dir = Bound::directory(dir)?.lock_directory()?;
    let _seal = seal(dir, &exe, false)?;
    if dir
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("preview-shell-")
    {
        let ack = crate::check::accessibility::WitnessAck::receiver(dir)?;
        let mut file = File::create_new(dir.join(format!("回执-{}.txt", std::process::id())))
            .map_err(|e| e.to_string())?;
        writeln!(
            file,
            "cwd={:?}",
            env::current_dir().map_err(|e| e.to_string())?
        )
        .map_err(|e| e.to_string())?;
        for (index, arg) in args.iter().enumerate() {
            writeln!(file, "argv[{index}]={arg:?}").map_err(|e| e.to_string())?;
        }
        drop(file);
        if let Some(ack) = ack {
            ack.wait()?;
        }
        return Ok(true);
    }
    let publish = || -> io::Result<()> {
        let tmp = dir.join(format!("{}.tmp", std::process::id()));
        let mut file = File::create_new(&tmp)?;
        let data: Vec<u8> = std::iter::once(env::current_dir()?.as_os_str())
            .chain(args.iter().map(OsString::as_os_str))
            .flat_map(|s| s.encode_wide().chain(Some(0)))
            .flat_map(u16::to_le_bytes)
            .collect();
        file.write_all(&data)?;
        drop(file);
        // Publish atomically without replacing an existing witness.
        fs::hard_link(&tmp, dir.join(REPORT))?;
        fs::remove_file(tmp)
    };
    publish().map_err(|e| e.to_string())?;
    Ok(true)
}

pub fn verify(report: &Path, args: &[OsString], cwd: Option<&Path>) -> AppResult<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let data = loop {
        match fs::read(report) {
            Ok(bytes) => break bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("回执不可用：{e}")),
        }
    };
    // Keep the published name occupied briefly. A racing second witness
    // cannot replace it and leaves its own PID.tmp. This is an observation
    // window, not proof about processes started arbitrarily late.
    thread::sleep(Duration::from_millis(200));
    let dir = report.parent().ok_or("缺少隔离回执目录")?;
    if !isolated(dir) {
        return Err("非隔离回执目录".into());
    }
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let file = entry.map_err(|e| e.to_string())?.file_name();
        if file
            .to_str()
            .and_then(|n| n.strip_suffix(".tmp"))
            .is_some_and(|pid| pid.parse::<u32>().is_ok())
        {
            return Err("发现未发布的见证回执，可能重复启动".into());
        }
    }
    println!("PASS witness publication: one report, no PID.tmp at +200ms");
    if data.len() % 2 != 0 {
        return Err("回执截断".into());
    }
    let wide: Vec<u16> = data
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    let fields: Vec<_> = wide
        .strip_suffix(&[0])
        .ok_or("回执截断")?
        .split(|u| *u == 0)
        .map(OsString::from_wide)
        .collect();
    if cwd.is_some_and(|p| p != Path::new(&fields[0])) || fields[1..] != *args {
        return Err("接收工作目录或参数不匹配".into());
    }
    println!(
        "witness cwd_checked={} argv_count={}",
        cwd.is_some(),
        args.len()
    );
    Ok(())
}
