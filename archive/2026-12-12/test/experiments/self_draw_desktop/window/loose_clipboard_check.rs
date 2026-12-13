//! A desktop alone does NOT isolate the clipboard. Only exercise actual Shell
//! cut/copy/paste after creating a separate window station in a child process.
use super::*;
use crate::window::loose::Shortcut;

#[test]
#[ignore = "uses a separate child process, non-interactive window station and disposable directory"]
fn shell_shortcuts_copy_and_cut_into_wallpaper_directory() -> Result<()> {
    const CHILD: &str = "DESKTOP_DRAWING_PRIVATE_CLIPBOARD_TEST";
    if std::env::var_os(CHILD).is_none() {
        let name = std::thread::current().name().unwrap().to_owned();
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", &name, "--ignored", "--nocapture"])
            .env(CHILD, "1")
            .spawn()?;
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(code) = child.try_wait()? {
                assert!(code.success(), "private clipboard child: {code}");
                return Ok(());
            }
            if Instant::now() > until {
                child.kill()?;
                child.wait()?;
                return Err("private clipboard operation timed out".into());
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    unsafe {
        let old = GetProcessWindowStation();
        let name: Vec<_> = format!(
            "DesktopDrawing.Clipboard.{}.{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        )
        .encode_utf16()
        .chain([0])
        .collect();
        let station = CreateWindowStationW(name.as_ptr(), 0, 0x003f, std::ptr::null());
        if station.is_null() {
            return Err(format!(
                "create private station: {}",
                std::io::Error::last_os_error()
            )
            .into());
        }
        if station == old {
            return Err("private station is not isolated".into());
        }
        if SetProcessWindowStation(station) == 0 {
            return Err(format!(
                "attach private station: {}",
                std::io::Error::last_os_error()
            )
            .into());
        }
        let desk = CreateDesktopW(
            w!("Clip").as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            DESKTOP_CREATEWINDOW
                | DESKTOP_READOBJECTS
                | DESKTOP_WRITEOBJECTS
                | DESKTOP_CREATEMENU
                | DESKTOP_ENUMERATE
                | DESKTOP_HOOKCONTROL,
            std::ptr::null(),
        );
        if desk.is_null() {
            return Err(format!(
                "create private desktop: {}",
                std::io::Error::last_os_error()
            )
            .into());
        }
        if SetThreadDesktop(desk) == 0 {
            return Err(format!(
                "attach private desktop: {}",
                std::io::Error::last_os_error()
            )
            .into());
        }
        OleInitialize(None)?;
    }
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!(
            "clipboard-{}",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
    let dst = out.join("desktop");
    fs::create_dir_all(&dst)?;
    let a = out.join("copy.txt");
    let b = out.join("cut.txt");
    fs::write(&a, b"copy")?;
    fs::write(&b, b"cut")?;
    let probe = Probe::new_in(&[&a, &b], true, Some(out.join("layout.json")))?;
    probe
        .state
        .bind_transfer_at(probe.hwnd, Some(dst.clone()))?;
    for (i, path, op) in [(0, &a, Shortcut::Copy), (1, &b, Shortcut::Cut)] {
        let id = probe.state.model.borrow().entries[i].id;
        probe.state.shell_shortcut(probe.hwnd, op, &[id], false)?;
        probe
            .state
            .shell_shortcut(probe.hwnd, Shortcut::Paste, &[], false)?;
        let new = dst.join(path.file_name().unwrap());
        let until = Instant::now() + Duration::from_secs(4);
        while !new.exists() && Instant::now() < until {
            pump();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            fs::read(new)?,
            if i == 0 { &b"copy"[..] } else { &b"cut"[..] }
        );
        assert_eq!(path.exists(), i == 0);
    }
    drop(probe);
    unsafe {
        OleUninitialize();
    }
    // The child exits with the isolated station: never restore or open WinSta0's clipboard.
    Ok(())
}
