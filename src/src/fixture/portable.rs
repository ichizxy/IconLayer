//! Standalone package smoke test. No Shell dispatch, COM apartment, desktop
//! or profile lookup. Only an explicitly allocated test workspace is valid.
use super::{Samples, fresh_dir, receipt, receiver, runtime, verify};
use crate::{AppResult, fixture::fixed, menu, session::TEST_ROOT, snapshot::Bound, window::Window};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::Command,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const READY: &str = "portable-ready.json";
const SUCCESS: &str = r#"{"check":"portable","schema":1,"root":"test","status":"pass"}"#;

fn io_error(e: io::Error) -> String {
    format!("便携检查 I/O 错误：{:?}", e.kind())
}

fn receiver_check() -> AppResult<()> {
    let dir = fresh_dir("shell")?;
    let _owner = Bound::directory(&dir)?.lock_directory()?;
    let cwd = dir.join("工作 folder");
    fs::create_dir(&cwd).map_err(io_error)?;
    let _cwd = Bound::directory(&cwd)?.lock_directory()?;
    let (exe, report) = receipt(&dir)?;
    let _pin = fixed::read_lease(&exe).map_err(io_error)?;
    let original = env::current_exe().map_err(io_error)?;
    let _image = fixed::read_lease(&original).map_err(io_error)?;
    let copy_dir = fresh_dir("shell")?;
    let _copy_dir = Bound::directory(&copy_dir)?.lock_directory()?;
    let copy = copy_dir.join(receiver::EXE);
    io::copy(
        &mut File::open(&exe).map_err(io_error)?,
        &mut File::create_new(&copy).map_err(io_error)?,
    )
    .map_err(io_error)?;
    let _copy = fixed::read_lease(&copy).map_err(io_error)?;
    let bytes = fs::read(original).map_err(io_error)?;
    if fs::read(&exe).map_err(io_error)? != bytes || fs::read(&copy).map_err(io_error)? != bytes {
        return Err("接收器映像不匹配".into());
    }
    let args = [OsString::from("--启动"), OsString::from("带 空格 English")];
    let launch = |path: &Path| {
        let mut child = Command::new(path);
        child
            .current_dir(&cwd)
            .args(&args)
            .creation_flags(CREATE_NO_WINDOW.0);
        child
    };
    let invalid = launch(&exe)
        .env(TEST_ROOT, cwd.join("不存在"))
        .output()
        .map_err(io_error)?;
    if invalid.status.code() != Some(1)
        || !String::from_utf8_lossy(&invalid.stderr).contains(TEST_ROOT)
        || report.exists()
    {
        return Err("不可用的测试根未被拒绝".into());
    }
    let copied = launch(&copy).output().map_err(io_error)?;
    if copied.status.code() != Some(1)
        || !String::from_utf8_lossy(&copied.stderr).contains("接收器未登记")
        || fs::read_dir(&copy_dir).map_err(io_error)?.count() != 1
    {
        return Err("未登记的接收器副本未被拒绝".into());
    }
    let accepted = launch(&exe).output().map_err(io_error)?;
    if !accepted.status.success() {
        return Err("本次接收器未完成".into());
    }
    verify(&report, &args, Some(&cwd))?;
    println!(
        r#"{{"case":"receiver","cwd_match":true,"argv_count":2,"receipts":1,"copy_exit":1,"bad_root_exit":1,"status":"pass"}}"#
    );
    Ok(())
}

fn run() -> AppResult<()> {
    let target = runtime::fresh_test_target()?;
    if cfg!(feature = "portable") {
        let root = runtime::local_data()?;
        if env::current_exe().map_err(io_error)?.parent() != Some(root.as_path())
            || runtime::app_folder(&root, "config")? != "config"
            || runtime::app_folder(&root, "data")? != "data"
            || runtime::app_folder(&target, "data")? != "IconLayer"
        {
            return Err("便携存储目录不匹配".into());
        }
        println!(r#"{{"storage":"portable"}}"#);
    } else {
        println!(r#"{{"storage":"profile"}}"#);
    }
    // Check the installed image's selector, never dispatch a desktop session.
    let (entry, expected) = if cfg!(feature = "desktop") {
        ("desktop", menu::parse(&["--takeover".into()])?)
    } else {
        ("preview", (menu::Source::Preview, menu::Mode::Native))
    };
    if crate::interactive_mode(&[])? != expected {
        return Err("程序的默认启动模式与构建类型不符".into());
    }
    println!(r#"{{"case":"entry","no_arguments":"{entry}","status":"pass"}}"#);
    let (guard, items) = Samples::create()?;
    if guard.dir.parent() != Some(&target)
        || items.len() != 12
        || fs::read(guard.dir.join(super::LONG)).map_err(io_error)? != b"Isolated sample\r\n"
        || guard
            .dir
            .join(super::MISSING_NAME)
            .try_exists()
            .map_err(io_error)?
    {
        return Err("默认预览样本不匹配".into());
    }
    Window::portable_layout(&target, items)?;
    drop(guard);
    println!(
        r#"{{"case":"preview","samples":12,"layouts_reopened":2,"geometry":"simulated","status":"pass"}}"#
    );
    receiver_check()?;
    let mut file = File::create_new(target.join(READY)).map_err(io_error)?;
    file.write_all(SUCCESS.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(io_error)
}

pub(crate) fn check() -> AppResult<()> {
    let result = run();
    if result.is_ok() {
        println!("{SUCCESS}");
    } else {
        println!(r#"{{"check":"portable","schema":1,"root":"test","status":"fail"}}"#);
    }
    result
}
