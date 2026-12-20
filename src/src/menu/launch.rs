//! Only an explicit selection from the live desktop can reach this boundary.
//! Neither an edited preference nor the current right-click target is an input.
#[cfg(test)]
mod process_tests;

use super::*;
use desktop_settings::UserAction;
use windows::{
    Win32::System::Threading::*,
    core::{HSTRING, PCWSTR, PWSTR, w},
};

pub(super) enum Target {
    Program { executable: String, args: String },
    Folder(shell::Pidl),
}

pub(super) fn dispatch(
    report: &mut Report,
    authorized: bool,
    action: UserAction,
    invoke: impl FnOnce(Target) -> windows::core::Result<()>,
) -> AppResult<()> {
    report.command = "user";
    if !authorized || report.count != 0 {
        return Err("用户命令需要有效的桌面会话".into());
    }
    let target = match action {
        UserAction::Application(executable) => Target::Program {
            executable,
            args: String::new(),
        },
        UserAction::Command { target, args } => Target::Program {
            executable: target,
            args,
        },
        UserAction::Folder(path) if std::path::Path::new(&path).is_dir() => {
            Target::Folder(shell::Pidl::new(path.as_ref()).map_err(|_| "无法打开目标文件夹")?)
        }
        _ => return Err("用户菜单项不可用".into()),
    };
    report.dispatch_owner = "user";
    report.stage = "invoke";
    report.invoke(|| invoke(target))
}

impl Target {
    pub(super) fn start(self, owner: HWND) -> windows::core::Result<()> {
        match self {
            Self::Folder(id) => {
                let mut info = SHELLEXECUTEINFOW {
                    cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                    fMask: SEE_MASK_INVOKEIDLIST
                        | SEE_MASK_NOASYNC
                        | SEE_MASK_FLAG_NO_UI
                        | SEE_MASK_UNICODE,
                    hwnd: owner,
                    lpVerb: w!("open"),
                    lpIDList: id.ptr().cast_mut().cast(),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                unsafe { ShellExecuteExW(&mut info) }
            }
            Self::Program { executable, args } => {
                // lpApplicationName fixes the executable independently of argv[0].
                // The settings codec accepts only drive-qualified .exe targets.
                let mut line = format!("\"{executable}\" {args}")
                    .encode_utf16()
                    .chain([0])
                    .collect::<Vec<_>>();
                let startup = STARTUPINFOW {
                    cb: size_of::<STARTUPINFOW>() as u32,
                    ..Default::default()
                };
                let mut process = PROCESS_INFORMATION::default();
                unsafe {
                    CreateProcessW(
                        &HSTRING::from(executable),
                        Some(PWSTR(line.as_mut_ptr())),
                        None,
                        None,
                        false,
                        PROCESS_CREATION_FLAGS::default(),
                        None,
                        PCWSTR::null(),
                        &startup,
                        &mut process,
                    )?;
                    let _ = CloseHandle(process.hThread);
                    let _ = CloseHandle(process.hProcess);
                }
                Ok(())
            }
        }
    }
}

#[test]
fn user_dispatch_accepts_only_one_authorized_selection() -> AppResult<()> {
    let executable = r"C:\Fixture Apps\sample.exe";
    let args = r#""first arg" %1 & $file "#;
    let action = UserAction::Command {
        target: executable.into(),
        args: args.into(),
    };
    let mut report = Report::default();
    assert!(dispatch(&mut report, false, action.clone(), |_| panic!()).is_err());
    assert!(dispatch(&mut report, true, UserAction::Separator, |_| panic!()).is_err());
    assert_eq!(report.count, 0);
    let mut calls = 0;
    let result = dispatch(&mut report, true, action.clone(), |target| {
        calls += 1;
        let Target::Program {
            executable: path,
            args: raw,
        } = target
        else {
            panic!()
        };
        assert_eq!((path.as_str(), raw.as_str()), (executable, args));
        Err(E_ACCESSDENIED.into())
    });
    assert!(result.is_err());
    assert_eq!(
        (
            calls,
            report.count,
            report.dispatch_owner,
            report.outcome(false)
        ),
        (1, 1, "user", "failed_or_unknown")
    );
    assert!(dispatch(&mut report, true, action, |_| panic!()).is_err());
    let mut report = Report::default();
    dispatch(
        &mut report,
        true,
        UserAction::Application(executable.into()),
        |target| {
            let Target::Program {
                executable: path,
                args,
            } = target
            else {
                panic!()
            };
            assert_eq!(path, executable);
            assert!(args.is_empty());
            Ok(())
        },
    )?;
    assert_eq!(report.outcome(true), "dispatched");
    Ok(())
}
