//! Native modal form; only an accepted, validated copy reaches the settings draft.
use super::*;
use desktop_settings::{MenuIcon, UserAction, tree::Kind};

const NAME: i32 = 10;
const TARGET: i32 = 11;
const ARGS: i32 = 12;
const ICON: i32 = 13;
const DEFAULTS: i32 = 14;
const BROWSE: i32 = 15;

#[derive(Clone, Copy)]
pub(super) enum NewItem {
    Separator,
    App,
    Folder,
    Command,
}

impl NewItem {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Separator => "分隔线",
            Self::App => "应用…",
            Self::Folder => "文件夹快捷入口…",
            Self::Command => "自定义命令…",
        }
    }
}

struct Editor<'a> {
    parent: &'a Dialog,
    scope: MenuScope,
    key: Option<String>,
    group: bool,
    action: Option<UserAction>,
    name: String,
    icon: Option<MenuIcon>,
    accepted: RefCell<Option<(Preferences, String)>>,
}

impl Dialog {
    pub(super) fn item_dialog(&self, index: Option<usize>, new: Option<NewItem>) -> AppResult<()> {
        let scope = self.scope();
        let (key, group, action, name, icon) = if let Some(i) = index {
            let view = self.view.borrow();
            let row = &view.model.rows()[i];
            let draft = self.draft.borrow();
            let key = &row.key;
            let action = draft.user_action(scope, key).cloned();
            if row.masked || row.kind.fixed() || matches!(action, Some(UserAction::Separator)) {
                return Ok(());
            }
            let group = row.kind == Kind::Folder;
            // Live Shell captions never become persisted aliases on an icon-only edit.
            let name = if group {
                row.label.clone()
            } else {
                draft.menu_name(scope, key).unwrap_or_default().to_owned()
            };
            (
                Some(key.clone()),
                group,
                action,
                name,
                draft.menu_icon(scope, key),
            )
        } else {
            let action = match new {
                Some(NewItem::App) => UserAction::Application(String::new()),
                Some(NewItem::Folder) => UserAction::Folder(String::new()),
                Some(NewItem::Command) => UserAction::Command {
                    target: String::new(),
                    args: String::new(),
                },
                _ => return Ok(()),
            };
            (None, false, Some(action), String::new(), None)
        };
        let editor = Editor {
            parent: self,
            scope,
            key,
            group,
            action,
            name,
            icon,
            accepted: RefCell::default(),
        };
        let ui = editor.template();
        let result = unsafe {
            DialogBoxIndirectParamW(
                None,
                ui.as_ptr().cast(),
                Some(self.hwnd),
                Some(procedure),
                LPARAM((&raw const editor) as isize),
            )
        };
        match MESSAGEBOX_RESULT(result as i32) {
            IDOK => {
                let (draft, key) = editor.accepted.take().ok_or("未取得编辑结果")?;
                self.draft.replace(draft);
                self.rebuild(Some(&key))
            }
            IDCANCEL => Ok(()),
            _ => Err("无法打开菜单项编辑窗口".into()),
        }
    }
}

impl Editor<'_> {
    // Standard DLGTEMPLATE: dialog units follow the system DPI and font.
    fn template(&self) -> Vec<u32> {
        let style = (WS_POPUP | WS_CAPTION | WS_SYSMENU).0
            | (DS_CENTER | DS_SETFONT | DS_MODALFRAME) as u32;
        let mut v = vec![
            style as u16,
            (style >> 16) as u16,
            0,
            0,
            0,
            0,
            0,
            190,
            0,
            0,
            0,
        ];
        let title = match self.action {
            Some(UserAction::Command { .. }) => "自定义命令",
            Some(UserAction::Folder(_)) => "文件夹快捷入口",
            Some(UserAction::Application(_)) => "应用快捷入口",
            _ if self.group => "编辑分组",
            _ => "名称与图标",
        };
        v.extend(title.encode_utf16().chain([0, 10]));
        v.extend("Microsoft YaHei UI".encode_utf16().chain([0]));
        let mut item = |class, id: i32, x, y, w, h, flags: u32, label: &str| {
            if v.len() % 2 != 0 {
                v.push(0);
            }
            v[4] += 1;
            let style = (WS_CHILD | WS_VISIBLE).0 | flags;
            v.extend([
                style as u16,
                (style >> 16) as u16,
                0,
                0,
                x,
                y,
                w,
                h,
                id as u16,
                0xffff,
                class,
            ]);
            v.extend(label.encode_utf16().chain([0, 0]));
        };
        let mut y = 10;
        for (id, label) in [
            (NAME, "名称"),
            (
                TARGET,
                if matches!(self.action, Some(UserAction::Folder(_))) {
                    "文件夹路径"
                } else {
                    "程序路径 (.exe)"
                },
            ),
            (ARGS, "参数"),
            (ICON, "图标"),
        ] {
            if id == TARGET && self.action.is_none()
                || id == ARGS && !matches!(self.action, Some(UserAction::Command { .. }))
            {
                continue;
            }
            item(0x82, 100 + id, 10, y, 170, 10, 0, label);
            y += 10;
            if id == ICON {
                item(
                    0x85,
                    id,
                    10,
                    y,
                    170,
                    90,
                    (WS_TABSTOP | WS_VSCROLL).0 | CBS_DROPDOWNLIST as u32,
                    "",
                );
            } else {
                item(
                    0x81,
                    id,
                    10,
                    y,
                    if id == TARGET { 126 } else { 170 },
                    14,
                    (WS_TABSTOP | WS_BORDER).0 | ES_AUTOHSCROLL as u32,
                    "",
                );
            }
            if id == TARGET {
                item(0x80, BROWSE, 141, y, 39, 14, WS_TABSTOP.0, "浏览…");
            }
            y += 19;
        }
        if self.action.is_none() && !self.group {
            item(0x80, DEFAULTS, 10, y, 52, 16, WS_TABSTOP.0, "恢复默认");
        }
        item(
            0x80,
            SAVE,
            89,
            y,
            43,
            16,
            WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32,
            "确定",
        );
        item(0x80, CANCEL, 137, y, 43, 16, WS_TABSTOP.0, "取消");
        v[8] = y + 26;
        v.chunks(2)
            .map(|s| u32::from(s[0]) | (u32::from(*s.get(1).unwrap_or(&0)) << 16))
            .collect()
    }

    fn init(&self, h: HWND) -> AppResult<()> {
        let put = |id, value: &str| {
            unsafe { SetWindowTextW(child(h, id), &HSTRING::from(value)) }.map_err(error)
        };
        put(NAME, &self.name)?;
        if let Some(action) = &self.action {
            match action {
                UserAction::Application(path) | UserAction::Folder(path) => put(TARGET, path)?,
                UserAction::Command { target, args } => {
                    put(TARGET, target)?;
                    put(ARGS, args)?;
                }
                UserAction::Separator => return Err("分隔线没有名称".into()),
            }
        } else if !self.group {
            send(
                child(h, NAME),
                EM_SETCUEBANNER,
                1,
                w!("使用原始名称").as_ptr() as isize,
            );
        }
        let list = child(h, ICON);
        for label in std::iter::once("默认").chain(MenuIcon::ALL.into_iter().map(|x| x.label())) {
            if send(
                list,
                CB_ADDSTRING,
                0,
                HSTRING::from(label).as_ptr() as isize,
            ) < 0
            {
                return Err("无法加载图标".into());
            }
        }
        let index = MenuIcon::ALL
            .iter()
            .position(|&x| Some(x) == self.icon)
            .map_or(0, |i| i + 1);
        send(list, CB_SETCURSEL, index, 0);
        Ok(())
    }

    fn accept(&self, h: HWND) -> AppResult<()> {
        let get = |id| {
            let edit = child(h, id);
            let mut data = vec![0; unsafe { GetWindowTextLengthW(edit) } as usize + 1];
            let n = unsafe { GetWindowTextW(edit, &mut data) };
            String::from_utf16_lossy(&data[..n as usize])
        };
        let index = send(child(h, ICON), CB_GETCURSEL, 0, 0);
        let icon = MenuIcon::ALL.get((index - 1) as usize).copied();
        let name = get(NAME);
        let name = name.trim();
        let mut p = self.parent.draft.borrow().clone();
        let scope = self.scope;
        let key = if let Some(action) = &self.action {
            let target = get(TARGET);
            let action = match action {
                UserAction::Folder(_) => UserAction::Folder(target),
                UserAction::Application(_) => UserAction::Application(target),
                UserAction::Command { .. } => UserAction::Command {
                    target,
                    args: get(ARGS),
                },
                UserAction::Separator => return Err("分隔线没有目标".into()),
            };
            if let Some(key) = &self.key {
                p.edit_user(scope, key, name, action)?;
                key.clone()
            } else {
                p.add_user(
                    scope,
                    &self.parent.directory.roots(scope),
                    None,
                    name,
                    action,
                )?
            }
        } else {
            let key = self.key.clone().ok_or("菜单项已失效")?;
            if self.group {
                p.rename_folder(scope, &key, name)?;
            }
            key
        };
        p.set_menu_style(
            scope,
            &key,
            (!self.group && !name.is_empty()).then_some(name),
            icon,
        )?;
        self.accepted.replace(Some((p, key)));
        Ok(())
    }
}

unsafe extern "system" fn procedure(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(h, GWLP_USERDATA, l.0);
        }
        let Some(e) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Editor).as_ref() else {
            return 0;
        };
        match msg {
            WM_INITDIALOG => {
                if e.init(h).is_err() {
                    let _ = EndDialog(h, -1);
                }
            }
            WM_COMMAND if w.0 == BROWSE as usize => {
                let folder = matches!(e.action, Some(UserAction::Folder(_)));
                if let Err(err) = browse(h, folder)
                    .map_err(error)
                    .and_then(|path| fill_target(h, folder, path.as_deref()))
                {
                    MessageBoxW(
                        Some(h),
                        &HSTRING::from(err),
                        w!("无法选择目标"),
                        MB_ICONWARNING,
                    );
                }
            }
            WM_COMMAND if w.0 == DEFAULTS as usize => {
                let _ = SetWindowTextW(child(h, NAME), w!(""));
                send(child(h, ICON), CB_SETCURSEL, 0, 0);
            }
            WM_COMMAND if w.0 == SAVE as usize => match e.accept(h) {
                Ok(()) => {
                    let _ = EndDialog(h, SAVE as isize);
                }
                Err(err) => {
                    MessageBoxW(
                        Some(h),
                        &HSTRING::from(err),
                        w!("无法保存菜单项"),
                        MB_ICONWARNING,
                    );
                }
            },
            WM_COMMAND if w.0 == CANCEL as usize => {
                let _ = EndDialog(h, CANCEL as isize);
            }
            _ => return 0,
        }
        1
    }
}

pub(crate) fn browse(h: HWND, folder: bool) -> windows::core::Result<Option<String>> {
    use windows::Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    };
    if crate::session::isolated() {
        return Ok(None);
    }
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut options = dialog.GetOptions()?
            | FOS_FORCEFILESYSTEM
            | FOS_PATHMUSTEXIST
            | FOS_DONTADDTORECENT
            | FOS_NOCHANGEDIR
            | FOS_NODEREFERENCELINKS;
        if folder {
            options |= FOS_PICKFOLDERS;
            dialog.SetTitle(w!("选择文件夹"))?;
        } else {
            options |= FOS_FILEMUSTEXIST;
            dialog.SetTitle(w!("选择应用"))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("应用程序"),
                pszSpec: w!("*.exe"),
            }])?;
        }
        dialog.SetOptions(options)?;
        if let Err(e) = dialog.Show(Some(h)) {
            if e.code() == ERROR_CANCELLED.to_hresult() || e.code() == E_ABORT {
                return Ok(None);
            }
            return Err(e);
        }
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(text?))
    }
}

pub(super) fn fill_target(h: HWND, folder: bool, path: Option<&str>) -> AppResult<()> {
    let Some(path) = path else { return Ok(()) };
    let target = std::path::Path::new(path);
    if !folder
        && !target
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err("请选择 .exe 应用程序".into());
    }
    unsafe {
        SetWindowTextW(child(h, TARGET), &HSTRING::from(path)).map_err(error)?;
        if GetWindowTextLengthW(child(h, NAME)) == 0 {
            let name = if folder {
                target.file_name()
            } else {
                target.file_stem()
            };
            SetWindowTextW(
                child(h, NAME),
                &HSTRING::from(name.and_then(|s| s.to_str()).unwrap_or(path)),
            )
            .map_err(error)?;
        }
    }
    Ok(())
}
