use super::*;

pub(super) fn run(
    fixture: &Fixture,
    destination: &std::path::Path,
) -> AppResult<serde_json::Value> {
    use windows::{
        Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::Interface,
    };
    let source = fixture.root.join("目录移动测试");
    fs::create_dir(&source)?;
    fs::create_dir(source.join("嵌套"))?;
    let bytes = b"folder contents stay intact";
    fs::write(source.join("嵌套/内容.bin"), bytes)?;
    let anchor = fixture.root.join("快捷方式真实目标.txt");
    fs::write(&anchor, bytes)?;
    let shortcut = fixture.root.join("快捷方式移动.lnk");
    let anchor_text = crate::platform::windows::wide(&anchor.to_string_lossy());
    let shortcut_text = crate::platform::windows::wide(&shortcut.to_string_lossy());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(anchor_text.as_ptr()))?;
        link.cast::<IPersistFile>()?
            .Save(PCWSTR(shortcut_text.as_ptr()), true)?;
    }
    let mut operations = Vec::new();
    for path in [&source, &shortcut] {
        let output = destination.join(path.file_name().ok_or("夹具名称为空")?);
        let (data, mut effect) = ole::source_data(&[path.clone().into()])?;
        let target = directory_target(destination)?;
        let point = POINTL::default();
        unsafe {
            target.DragEnter(&data, MK_LBUTTON, point, &mut effect)?;
            if !effect.contains(DROPEFFECT_MOVE) {
                let _ = target.DragLeave();
                return Err("原生目标未接受目录/快捷方式默认移动".into());
            }
            effect = DROPEFFECT_MOVE;
            target.Drop(&data, MODIFIERKEYS_FLAGS(0), point, &mut effect)?;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while (!output.exists() || path.exists()) && Instant::now() < deadline {
            unsafe {
                let mut message: MSG = zeroed();
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if path.exists() || !output.exists() {
            return Err("目录/快捷方式默认移动没有完成".into());
        }
        operations.push(serde_json::json!({"kind":if path == &source {"folder"} else {"shortcut"},"source_absent":true,"target_present":true,"returned_effect":effect.0}));
    }
    if fs::read(destination.join("目录移动测试/嵌套/内容.bin"))? != bytes
        || fs::read(&anchor)? != bytes
        || link_target(&destination.join("快捷方式移动.lnk"))? != ItemTarget::FileSystem(anchor)
    {
        return Err("目录内容或快捷方式目标错误".into());
    }
    Ok(
        serde_json::json!({"status":"passed","default_move":operations,"nested_bytes_unchanged":true,"shortcut_target_not_moved":true}),
    )
}
