//! Editor storage outlives its owned Window; all callbacks/child HWNDs stay on
//! the UI thread and no draft is committed before acceptance and registration.
use super::*;
use crate::ui::settings::{SettingsDraft, SettingsPage};
use window::Window;
use windows_sys::Win32::UI::{
    Controls::{
        BST_CHECKED, BST_UNCHECKED, ICC_HOTKEY_CLASS, ICC_TREEVIEW_CLASSES, INITCOMMONCONTROLSEX,
        InitCommonControlsEx,
    },
    Input::KeyboardAndMouse::EnableWindow,
};
mod appearance;
mod checks;
mod docks;
mod hotkey_rows;
mod layers;
mod navigation;
mod pages;
mod theme_transfer;

struct Editor {
    theme_service: Option<crate::application::themes::ThemeExchange>,
    images: Option<crate::application::images::ImageLibrary>,
    transfer: RefCell<Option<theme_transfer::Transfer>>,
    controls: Cell<[HWND; 5]>,
    frame_rate: Cell<HWND>,
    heading: Cell<HWND>,
    error: Cell<HWND>,
    hotkeys: RefCell<Option<hotkey_rows::Rows>>,
    layers: RefCell<Option<layers::Layers>>,
    docks: RefCell<Option<docks::Docks>>,
    appearance: RefCell<Option<appearance::AppearanceEditor>>,
    navigation: RefCell<Option<navigation::Navigation>>,
    pages: RefCell<Vec<Vec<HWND>>>,
    page: Cell<SettingsPage>,
    done: Cell<bool>,
    accepted: Cell<bool>,
}
pub(super) fn checked(control: HWND) -> bool {
    unsafe { SendMessageW(control, BM_GETCHECK, 0, 0) as u32 == BST_CHECKED }
}
pub(super) fn set_checked(control: HWND, value: bool) {
    unsafe {
        SendMessageW(
            control,
            BM_SETCHECK,
            if value { BST_CHECKED } else { BST_UNCHECKED } as usize,
            0,
        );
    }
}
impl Editor {
    fn show_page(&self, page: SettingsPage) {
        for (index, controls) in self.pages.borrow().iter().enumerate() {
            for control in controls {
                unsafe {
                    ShowWindow(
                        *control,
                        if index == page.index() {
                            SW_SHOWNOACTIVATE
                        } else {
                            SW_HIDE
                        },
                    );
                }
            }
        }
        self.page.set(page);
        unsafe {
            SetWindowTextW(self.heading.get(), wide(page.label()).as_ptr());
        }
    }
    fn select_page(&self, page: SettingsPage) {
        if let Some(navigation) = self.navigation.borrow().as_ref() {
            navigation.select(page);
        }
        self.show_page(page);
    }
    fn enable_shortcuts(&self) {
        if let Some(rows) = self.hotkeys.borrow().as_ref() {
            rows.enable(checked(self.controls.get()[2]));
        }
    }
    fn shortcuts(&self) -> Result<crate::domain::shortcuts::Shortcuts, String> {
        self.hotkeys
            .borrow()
            .as_ref()
            .ok_or("快捷键控件未就绪")?
            .read()
    }
    fn show_error(&self, error: &str) {
        unsafe {
            SetWindowTextW(self.error.get(), wide(error).as_ptr());
        }
    }
}
pub(in crate::platform::windows) fn edit_settings(
    draft: SettingsDraft,
    themes: Option<crate::application::themes::ThemeExchange>,
    images: Option<crate::application::images::ImageLibrary>,
) -> AppResult<Option<SettingsDraft>> {
    edit(draft, false, themes, images, None)
}
pub(super) fn probe(draft: SettingsDraft) -> AppResult<()> {
    let fixture = theme_transfer::checks::Fixture::new()?;
    super::background::probe()?;
    edit(
        draft,
        true,
        Some(fixture.service.clone()),
        None,
        Some(&fixture),
    )
    .map(|_| ())
}
fn edit(
    mut draft: SettingsDraft,
    check: bool,
    themes: Option<crate::application::themes::ThemeExchange>,
    images: Option<crate::application::images::ImageLibrary>,
    theme_check: Option<&theme_transfer::checks::Fixture>,
) -> AppResult<Option<SettingsDraft>> {
    draft.shortcuts.validate()?;
    let common = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_TREEVIEW_CLASSES | ICC_HOTKEY_CLASS,
    };
    if unsafe { InitCommonControlsEx(&common) } == 0 {
        return Err("无法初始化设置控件".into());
    }
    let editor = Editor {
        theme_service: themes,
        images,
        transfer: RefCell::new(None),
        controls: Cell::new([null_mut(); 5]),
        frame_rate: Cell::new(null_mut()),
        heading: Cell::new(null_mut()),
        error: Cell::new(null_mut()),
        hotkeys: RefCell::new(None),
        layers: RefCell::new(None),
        docks: RefCell::new(None),
        appearance: RefCell::new(None),
        navigation: RefCell::new(None),
        pages: RefCell::new(Vec::new()),
        page: Cell::new(draft.page),
        done: Cell::new(false),
        accepted: Cell::new(false),
    };
    let window = Window::new(
        &editor,
        "DesktopOrganizer.Settings.v2",
        "桌面整理设置",
        720,
        580,
        Some(procedure),
    )?;
    window.control("STATIC", "设置", 0, 0, [18, 20, 150, 26])?;
    editor
        .heading
        .set(window.control("STATIC", draft.page.label(), 0, 0, [194, 20, 498, 28])?);
    pages::build(&window, &editor, &draft)?;
    *editor.navigation.borrow_mut() = Some(navigation::Navigation::create(&window)?);
    editor.error.set(window.control(
        "EDIT",
        &draft.error,
        ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32 | WS_VSCROLL,
        90,
        [194, 466, 498, 48],
    )?);
    window.control(
        "BUTTON",
        "保存",
        BS_DEFPUSHBUTTON as u32 | WS_TABSTOP,
        IDOK as usize,
        [500, 530, 92, 32],
    )?;
    window.control(
        "BUTTON",
        "取消",
        BS_PUSHBUTTON as u32 | WS_TABSTOP,
        IDCANCEL as usize,
        [600, 530, 92, 32],
    )?;
    editor.select_page(draft.page);
    let running = if check {
        checks::run(&window, &editor, &draft, theme_check)
    } else {
        let focus = editor
            .navigation
            .borrow()
            .as_ref()
            .ok_or("设置目录未就绪")?
            .tree;
        window.run(&editor.done, focus)
    };
    // Cancel notification ownership before Window's HWND can be destroyed or
    // recycled, including the error/cancel paths. Slow storage stays detached.
    editor.transfer.borrow_mut().take();
    running?;
    if !editor.accepted.get() {
        return Ok(None);
    }
    let controls = editor.controls.get();
    draft.enabled = checked(controls[0]);
    draft.shown = draft.enabled && checked(controls[1]);
    draft.double_click_desktop = checked(controls[4]);
    draft.hotkey = checked(controls[2]);
    draft.shortcuts = editor.shortcuts()?;
    draft.layers = editor
        .layers
        .borrow()
        .as_ref()
        .ok_or("层序编辑尚未就绪")?
        .read();
    draft.page = editor.page.get();
    draft.appearance = editor
        .appearance
        .borrow()
        .as_ref()
        .ok_or("外观编辑未就绪")?
        .read()?;
    draft.docks = editor
        .docks
        .borrow()
        .as_ref()
        .ok_or("Dock 编辑未就绪")?
        .read()?;
    let index = unsafe { SendMessageW(editor.frame_rate.get(), CB_GETCURSEL, 0, 0) };
    draft.animation_fps = *crate::domain::preferences::FrameRate::ALL
        .get(index as usize)
        .ok_or("请选择动画帧率")?;
    if draft.startup.is_some() {
        draft.startup = Some(checked(controls[3]));
    }
    Ok(Some(draft))
}
unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            SetWindowLongPtrW(
                window,
                GWLP_USERDATA,
                (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
            );
        }
        if message == WM_NCDESTROY {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            return DefWindowProcW(window, message, w, l);
        }
        let pointer = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Editor;
        if let Some(editor) = pointer.as_ref() {
            if message == theme_transfer::READY {
                theme_transfer::completed(editor, window);
                return 0;
            }
            match message {
                DM_GETDEFID => return ((DC_HASDEFID as usize) << 16 | IDOK as usize) as isize,
                WM_CLOSE => {
                    editor.done.set(true);
                    return 0;
                }
                WM_NOTIFY => {
                    let page = {
                        let navigation = editor.navigation.borrow();
                        navigation.as_ref().and_then(|n| n.changed(l))
                    };
                    if let Some(page) = page {
                        editor.show_page(page);
                    }
                }
                WM_COMMAND => match w & 0xffff {
                    appearance::IMAGE => {
                        let current = editor
                            .appearance
                            .borrow()
                            .as_ref()
                            .map(|v| (v.current(), v.revision()));
                        if let Some((Ok(mut style), revision)) = current {
                            match super::background::edit(
                                window,
                                style.background.clone(),
                                editor.images.clone(),
                            ) {
                                Ok(Some(background)) => {
                                    style.background = background;
                                    if let Some(view) = editor.appearance.borrow().as_ref() {
                                        if let Err(e) = view.imported(style, revision) {
                                            editor.show_error(&e);
                                        }
                                    }
                                }
                                Err(e) => editor.show_error(&e.to_string()),
                                _ => {}
                            }
                        } else {
                            editor.show_error("请先修正外观页中的无效数值");
                        }
                        return 0;
                    }
                    appearance::IMPORT | appearance::EXPORT => {
                        if let Err(error) =
                            theme_transfer::choose(editor, window, w & 0xffff == appearance::EXPORT)
                        {
                            editor.show_error(&error.to_string());
                        }
                        return 0;
                    }
                    id if (1800..1808).contains(&id) && w >> 16 == EN_CHANGE as usize => {
                        if let Some(view) = editor.appearance.borrow().as_ref() {
                            view.field_changed(id);
                        }
                        return 0;
                    }
                    1607 if w >> 16 == EN_CHANGE as usize => {
                        if let Some(docks) = editor.docks.borrow().as_ref() {
                            docks.opacity_changed();
                        }
                        return 0;
                    }
                    1809 => {
                        if let Some(view) = editor.appearance.borrow().as_ref() {
                            view.mark_changed();
                        }
                        return 0;
                    }
                    appearance::CHOOSE => {
                        if w >> 16 == CBN_SELCHANGE as usize {
                            if let Some(view) = editor.appearance.borrow().as_ref() {
                                if let Err(error) = view.select() {
                                    editor.show_error(&error);
                                }
                            }
                        }
                        return 0;
                    }
                    id if (1701..=1704).contains(&id) || id == 1808 => {
                        if let Some(view) = editor.appearance.borrow().as_ref() {
                            if let Err(error) = view.command(id) {
                                editor.show_error(&error);
                            }
                        }
                        return 0;
                    }
                    docks::CHOOSE => {
                        if w >> 16 == CBN_SELCHANGE as usize {
                            if let Some(docks) = editor.docks.borrow().as_ref() {
                                if let Err(error) = docks.select() {
                                    editor.show_error(&error);
                                }
                            }
                        }
                        return 0;
                    }
                    docks::RESET => {
                        if let Some(docks) = editor.docks.borrow().as_ref() {
                            docks.reset();
                        }
                        return 0;
                    }
                    super::dock::controls::ENABLE => {
                        if let Some(docks) = editor.docks.borrow().as_ref() {
                            docks.enable();
                        }
                        return 0;
                    }
                    id if (layers::FIRST..layers::FIRST + 5).contains(&id) => {
                        if let Some(layers) = editor.layers.borrow().as_ref() {
                            layers.command(id);
                        }
                        return 0;
                    }
                    id if id == IDOK as usize => {
                        if editor.transfer.borrow().is_some() {
                            editor.show_error("主题任务尚未完成，可继续编辑或取消。");
                            return 0;
                        }
                        if let Some(view) = editor.appearance.borrow().as_ref() {
                            if let Err(error) = view.read() {
                                editor.select_page(SettingsPage::Appearance);
                                editor.show_error(&error);
                                return 0;
                            }
                        }
                        if let Some(docks) = editor.docks.borrow().as_ref() {
                            if let Err(error) = docks.read() {
                                editor.select_page(SettingsPage::Dock);
                                editor.show_error(&error);
                                return 0;
                            }
                        }
                        if let Err(error) = editor.shortcuts() {
                            editor.select_page(SettingsPage::Shortcuts);
                            editor.show_error(&error);
                            return 0;
                        }
                        editor.accepted.set(true);
                        editor.done.set(true);
                        return 0;
                    }
                    id if id == IDCANCEL as usize => {
                        editor.done.set(true);
                        return 0;
                    }
                    10 => {
                        let controls = editor.controls.get();
                        EnableWindow(controls[1], checked(controls[0]) as i32);
                        if checked(controls[0]) {
                            set_checked(controls[1], true);
                        }
                        return 0;
                    }
                    12 => {
                        editor.enable_shortcuts();
                        return 0;
                    }
                    hotkey_rows::RESTORE => {
                        if let Some(rows) = editor.hotkeys.borrow().as_ref() {
                            rows.write(&Default::default());
                        }
                        set_checked(editor.controls.get()[2], true);
                        editor.enable_shortcuts();
                        editor.show_error("");
                        return 0;
                    }
                    id if (hotkey_rows::CLEAR..hotkey_rows::CLEAR + 4).contains(&id) => {
                        if let Some(rows) = editor.hotkeys.borrow().as_ref() {
                            rows.clear(id - hotkey_rows::CLEAR);
                        }
                        return 0;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        DefWindowProcW(window, message, w, l)
    }
}
