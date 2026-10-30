use super::*;
use std::{
    fs,
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub(super) struct Fixture {
    root: PathBuf,
    source: PathBuf,
    pub library: ImageLibrary,
}
impl Fixture {
    pub fn new() -> AppResult<Self> {
        static SERIAL: AtomicU32 = AtomicU32::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .join(format!(
                "background-dialog-{}-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&root)?;
        // A two-pixel BMP, generated solely inside the project test directory.
        let mut bmp = vec![0u8; 62];
        bmp[..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&62u32.to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&2u32.to_le_bytes());
        bmp[22..26].copy_from_slice(&1u32.to_le_bytes());
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
        bmp[54..60].copy_from_slice(&[0, 0, 255, 255, 0, 0]);
        let source = root.join("source.bmp");
        fs::write(&source, bmp)?;
        let library = ImageLibrary::new(crate::infrastructure::images::LocalImages::new(
            root.join("images"),
            crate::platform::windows::image_decoder::WicDecoder,
            crate::platform::windows::atomic_file::publish,
        ));
        Ok(Self {
            root,
            source,
            library,
        })
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        if let (Ok(root), Ok(base)) = (self.root.canonicalize(), base.canonicalize()) {
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("background-dialog-")
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
fn pump(window: HWND, editor: &Editor) -> AppResult<()> {
    let until = Instant::now() + Duration::from_secs(5);
    while editor.job.borrow().is_some() && Instant::now() < until {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, window, 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    PostQuitMessage(message.wParam as i32);
                    return Err("图片检查收到退出".into());
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if editor.job.borrow().is_some() {
        Err("图片工作线程结果未到达实际窗口".into())
    } else {
        Ok(())
    }
}
pub(super) fn run(
    window: &window::Window<'_>,
    editor: &Editor,
    value: Option<Background>,
    fixture: &Fixture,
) -> AppResult<()> {
    window.verify_layout()?;
    if editor.read()? != value {
        return Err("图片编辑/DPI 改变原始精度".into());
    }
    let before = fs::read(&fixture.source)?;
    editor.start(window.handle, fixture.source.clone())?;
    if unsafe { IsWindowEnabled(GetDlgItem(window.handle, IDOK)) } != 0
        || unsafe { IsWindowEnabled(GetDlgItem(window.handle, IDCANCEL)) } == 0
    {
        return Err("图片加载未限制保存或意外禁用取消".into());
    }
    unsafe {
        SendMessageW(window.handle, WM_COMMAND, IDOK as usize, 0);
    }
    if editor.accepted.get() {
        return Err("图片未加载完成即接受草稿".into());
    }
    pump(window.handle, editor)?;
    let imported = editor.read()?.ok_or("图片导入没有草稿")?;
    let loaded = fixture.library.repository.load(&imported.asset)?;
    if loaded.pixels != vec![0xffff0000, 0xff0000ff]
        || imported.opacity != 1
        || imported.fit != ImageFit::Contain
        || !imported.auto_theme
        || before != fs::read(&fixture.source)?
    {
        return Err("图片导入改变选项/源文件或解码错误".into());
    }
    editor.start(window.handle, fixture.root.join("missing.png"))?;
    pump(window.handle, editor)?;
    if editor.read()? != Some(imported)
        || !window::text(editor.fields.get()[3]).contains("失败")
        || unsafe { IsWindowEnabled(GetDlgItem(window.handle, IDOK)) } == 0
    {
        return Err("图片失败未保留草稿或恢复入口".into());
    }
    unsafe {
        SetWindowTextW(editor.fields.get()[1], wide("0").as_ptr());
    }
    if editor.read()?.unwrap().opacity != 0 {
        return Err("图片强度显式零未生效".into());
    }
    unsafe {
        SendMessageW(window.handle, WM_COMMAND, 202, 0);
    }
    if editor.read()?.is_some() {
        return Err("移除图片未清空草稿".into());
    }
    unsafe {
        SendMessageW(window.handle, READY, 0, 0);
        SendMessageW(window.handle, WM_COMMAND, IDCANCEL as usize, 0);
    }
    if editor.accepted.get() {
        return Err("取消图片保存了草稿".into());
    }
    println!(
        "{{\"background_editor_dpi_precision_remove\":true,\"background_async_wic_import_failure_cancel\":true}}"
    );
    Ok(())
}
