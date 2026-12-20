use super::*;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{self, Command},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> io::Result<Self> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("菜单 & 测试 {}-{nonce}", process::id()));
        fs::create_dir(&root)?;
        Ok(Self(root))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while let Err(error) = fs::remove_dir_all(&self.0) {
            if Instant::now() >= deadline {
                if thread::panicking() {
                    eprintln!("测试目录清理失败: {:?}", error.kind());
                    return;
                }
                panic!("测试目录清理失败: {:?}", error.kind());
            }
            thread::sleep(Duration::from_millis(30));
        }
    }
}

#[test]
fn folder_selection_resolves_the_requested_directory_without_opening_it() -> AppResult<()> {
    let _com = shell::Apartment::enter()?;
    let root = Fixture::new().map_err(|_| "无法创建测试目录")?;
    let expected = shell::Pidl::new(root.0.as_os_str()).map_err(|_| "无法解析测试目录")?;
    let mut report = Report::default();
    dispatch(
        &mut report,
        true,
        UserAction::Folder(root.0.to_str().unwrap().into()),
        |target| {
            let Target::Folder(id) = target else {
                panic!("文件夹目标类型错误")
            };
            assert!(unsafe { ILIsEqual(expected.ptr(), id.ptr()) }.as_bool());
            Ok(())
        },
    )?;
    assert_eq!(report.count, 1);
    Ok(())
}

#[test]
#[ignore = "编译并启动两个独立的无害记录程序"]
fn user_actions_launch_once_with_inherited_cwd_and_literal_arguments() -> AppResult<()> {
    let root = Fixture::new().map_err(|_| "无法创建测试目录")?;
    let app = root.0.join("应用 & 入口.exe");
    let command = root.0.join("命令 %1.exe");
    // No shell, no test harness arguments, and no mutation of the test process's environment.
    let build = Command::new("rustc")
        .arg("--edition=2024")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/menu/launch/recorder.rs"))
        .arg("-o")
        .arg(&app)
        .env(
            "EXPECTED_CWD",
            env::current_dir().map_err(|_| "无法获取工作目录")?,
        )
        .output()
        .map_err(|_| "无法启动 rustc")?;
    assert!(build.status.success(), "记录程序编译失败");
    fs::copy(&app, &command).map_err(|_| "无法准备命令程序")?;

    for (exe, action) in [
        (&app, UserAction::Application(app.to_str().unwrap().into())),
        (
            &command,
            UserAction::Command {
                target: command.to_str().unwrap().into(),
                args: r#""中文 空格" "" "%1 & $file" "a\"b" "尾部\\""#.into(),
            },
        ),
    ] {
        let mut report = Report::default();
        dispatch(&mut report, true, action.clone(), |target| {
            let Target::Program { executable, .. } = &target else {
                panic!("程序目标类型错误")
            };
            assert!(Path::new(executable) == exe);
            target.start(HWND::default())
        })?;
        assert_eq!(report.outcome(true), "dispatched");
        assert!(dispatch(&mut report, true, action, |_| panic!()).is_err());

        // CreateProcessW returns before main. Windows holds the executable image
        // until the last instance exits, so wait for release before counting.
        let deadline = Instant::now() + Duration::from_secs(15);
        while fs::remove_file(exe).is_err() {
            assert!(Instant::now() < deadline, "记录程序未退出或文件仍被占用");
            thread::sleep(Duration::from_millis(30));
        }
        let records = fs::read(exe.with_extension("result")).map_err(|_| "未收到启动记录")?;
        assert_eq!(records.len(), 1, "实际启动次数错误");
        assert_eq!(records[0], 0, "程序、工作目录或实参不匹配");
    }
    Ok(())
}
