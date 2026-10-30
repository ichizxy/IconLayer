use super::*;
use crate::{
    application::{AppResult, ports::ThemeRepository, themes::ThemeExchange},
    domain::appearance::Appearance,
    infrastructure::themes::LocalThemes,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
struct Gate {
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}
struct Repository {
    inner: LocalThemes,
    gate: Arc<Mutex<Option<Gate>>>,
}
impl ThemeRepository for Repository {
    fn import(&self, path: &Path) -> AppResult<Appearance> {
        let gate = { self.gate.lock().map_err(|_| "主题检查门不可用")?.take() };
        if let Some(gate) = gate {
            gate.entered.send(())?;
            gate.release.recv()?;
        }
        self.inner.import(path)
    }
    fn export(&self, directory: &Path, appearance: &Appearance) -> AppResult<PathBuf> {
        self.inner.export(directory, appearance)
    }
}
pub(in crate::platform::windows::dialog::settings) struct Fixture {
    pub service: ThemeExchange,
    base: PathBuf,
    root: PathBuf,
    input: PathBuf,
    expected: Appearance,
    gate: Arc<Mutex<Option<Gate>>>,
}
impl Fixture {
    pub fn new() -> AppResult<Self> {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        fs::create_dir_all(&base)?;
        let root = base.join(format!(
            "theme-dialog-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&root)?;
        let gate = Arc::new(Mutex::new(None));
        let inner = LocalThemes::new(crate::platform::windows::atomic_file::publish);
        let expected = Appearance {
            title_visible: false,
            corner_radius: 24,
            ..Appearance::light()
        };
        let input = inner.export(&root, &expected)?;
        let service = ThemeExchange::new(Repository {
            inner,
            gate: gate.clone(),
        });
        Ok(Self {
            service,
            base,
            root,
            input,
            expected,
            gate,
        })
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let (Ok(root), Ok(base)) = (self.root.canonicalize(), self.base.canonicalize()) {
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("theme-dialog-")
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
fn pump(editor: &Editor, window: HWND) -> AppResult<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while editor.transfer.borrow().is_some() && Instant::now() < deadline {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, window, 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    PostQuitMessage(message.wParam as i32);
                    return Err("主题界面检查收到退出".into());
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if editor.transfer.borrow().is_some() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    if editor.transfer.borrow().is_some() {
        return Err("主题后台结果没有到达实际设置窗口".into());
    }
    Ok(())
}
pub(in crate::platform::windows::dialog::settings) fn run(
    window: &Window<'_>,
    editor: &Editor,
    fixture: &Fixture,
) -> AppResult<()> {
    let shortcuts = editor.shortcuts()?;
    let original = editor.appearance.borrow().as_ref().unwrap().current()?;
    start(
        editor,
        window.handle,
        ThemeRequest::Export {
            directory: fixture.root.clone(),
            appearance: original.clone(),
        },
    )?;
    if start(
        editor,
        window.handle,
        ThemeRequest::Import(fixture.input.clone()),
    )
    .is_ok()
    {
        return Err("主题界面允许覆盖在途任务".into());
    }
    pump(editor, window.handle)?;
    let exported = fs::read_dir(&fixture.root)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p != &fixture.input && p.extension().is_some_and(|e| e == "deskbox-theme"))
        .ok_or("界面未导出独立主题文件")?;
    if LocalThemes::new(crate::platform::windows::atomic_file::publish).import(&exported)?
        != original
        || editor.appearance.borrow().as_ref().unwrap().current()? != original
    {
        return Err("导出改变草稿或导出内容错误".into());
    }
    start(
        editor,
        window.handle,
        ThemeRequest::Import(fixture.input.clone()),
    )?;
    pump(editor, window.handle)?;
    if editor.appearance.borrow().as_ref().unwrap().current()? != fixture.expected
        || !window::text(editor.error.get()).contains("保存后应用")
    {
        return Err("导入没有进入草稿或没有说明保存边界".into());
    }
    let (entered, seen) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    *fixture.gate.lock().map_err(|_| "主题检查门不可用")? = Some(Gate {
        entered,
        release: wait,
    });
    start(
        editor,
        window.handle,
        ThemeRequest::Import(fixture.input.clone()),
    )?;
    seen.recv_timeout(Duration::from_secs(3))?;
    if unsafe { IsWindowEnabled(GetDlgItem(window.handle, IDOK)) } != 0
        || unsafe { IsWindowEnabled(GetDlgItem(window.handle, IDCANCEL)) } == 0
    {
        return Err("主题在途没有禁用保存或错误禁用取消".into());
    }
    unsafe {
        SendMessageW(window.handle, WM_COMMAND, IDOK as usize, 0);
    }
    if editor.accepted.get() || editor.done.get() {
        return Err("主题在途仍接受设置".into());
    }
    editor.appearance.borrow().as_ref().unwrap().command(1701)?;
    let edited = editor.appearance.borrow().as_ref().unwrap().current()?;
    release.send(())?;
    pump(editor, window.handle)?;
    if editor.appearance.borrow().as_ref().unwrap().current()? != edited
        || !window::text(editor.error.get()).contains("已编辑")
    {
        return Err("迟到主题覆盖新编辑或没有说明拒绝".into());
    }
    let invalid = fixture.root.join("invalid.deskbox-theme");
    fs::write(&invalid, b"{\"format\":\"not a theme\"}")?;
    start(editor, window.handle, ThemeRequest::Import(invalid))?;
    pump(editor, window.handle)?;
    if editor.appearance.borrow().as_ref().unwrap().current()? != edited
        || !window::text(editor.error.get()).contains("失败")
    {
        return Err("失败导入改变了草稿或没有原因".into());
    }
    unsafe {
        SendMessageW(window.handle, READY, 0, 0);
    }
    if editor.shortcuts()? != shortcuts
        || unsafe { IsWindowEnabled(GetDlgItem(window.handle, IDOK)) } == 0
    {
        return Err("主题文件改变快捷键或未恢复保存入口".into());
    }
    Ok(())
}
