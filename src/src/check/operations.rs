//! The desktop receives real window messages. Only this STA's private
//! keyboard array is changed. No physical input, clipboard or Recycle Bin.
use super::*;
#[cfg(test)]
mod matrix;
#[cfg(test)]
pub(crate) fn matrix_rule() -> Option<bool> {
    TRACE.with_borrow(|t| t.as_ref().and_then(|t| t.matrix))
}
use crate::operations::Command::*;
use crate::{
    fixture,
    menu::{Mode, probe},
    operations::{Command, observe},
    shell::error,
    snapshot::Bound,
};
use std::{cell::RefCell, fs, os::windows::fs::OpenOptionsExt, path::PathBuf};
use windows::Win32::{
    Storage::FileSystem::*,
    UI::{Controls::EM_GETSEL, Input::KeyboardAndMouse::*},
};

#[derive(Default)]
struct Trace {
    #[cfg(test)]
    matrix: Option<bool>,
    bin: Option<Bound>,
    right_cancel: bool,
    edit: Option<(usize, usize)>,
    edit_undo: Option<bool>,
    force_folder: bool,
    menu_key: Option<Command>,
}

thread_local! {static TRACE:RefCell<Option<Trace>>=const{RefCell::new(None)};}

pub(crate) fn active() -> bool {
    TRACE.with_borrow(Option::is_some)
}
pub(crate) fn force_folder() -> bool {
    TRACE.with_borrow(|t| t.as_ref().is_some_and(|t| t.force_folder))
}
pub(crate) fn take_key() -> Option<Command> {
    TRACE.with_borrow_mut(|t| t.as_mut().and_then(|t| t.menu_key.take()))
}

// A generated folder negotiates a normal OLE hover. Map its validated
// identity only for this one private case; production still requires a
// canonical comparison with the known Shell object.
pub(crate) fn substitute(name: &std::ffi::OsStr) -> bool {
    let bin = TRACE.with_borrow(|t| t.as_ref().and_then(|t| t.bin.clone()));
    bin.is_some_and(|b| b.source == name && b.valid())
}
pub(crate) fn cancel_right(owner: HWND) -> bool {
    let test = TRACE.with_borrow(|t| t.as_ref().is_some_and(|t| t.bin.is_some()));
    if !test {
        return true;
    }
    let sent =
        unsafe { PostMessageW(Some(owner), WM_KEYDOWN, WPARAM(VK_ESCAPE.0 as _), LPARAM(1)) }
            .is_ok();
    TRACE.with_borrow_mut(|t| t.as_mut().unwrap().right_cancel = sent);
    sent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observations_are_scoped_to_one_file_case() {
        crate::session::isolate();
        observe::dispatched(Cut);
        observe::menu_state(Some(true), Some(true), true);
        assert!(observe::menu().is_none());
        assert!(!active());
        let ((), observed) = observe::capture(|| {
            observe::dispatched(Copy);
            observe::menu_state(Some(false), None, true);
            observe::dispatched(Paste);
            observe::menu_state(None, Some(true), false);
        });
        assert_eq!(observed.calls, [Copy, Paste]);
        let menu = observed.menu.unwrap();
        assert_eq!(menu.paste, None);
        assert_eq!(menu.link, Some(true));
        assert!(!menu.undo);
        assert!(observe::menu().is_none());
        assert!(!active());
    }
}

pub(crate) fn count_paste(action: impl FnOnce() -> AppResult<()>) -> AppResult<()> {
    verify!(isolated() && !active());
    TRACE.set(Some(Trace::default()));
    let (result, observed) = observe::capture(action);
    TRACE.take().ok_or("缺少分派记录")?;
    let calls = observed.calls;
    println!(
        r#"{{"capacity":"paste_dispatch","expected":1,"actual":{}}}"#,
        calls.len()
    );
    verify!(calls == [Paste]);
    result
}

pub(crate) fn editor(hwnd: HWND) {
    if TRACE.with_borrow(Option::is_some) {
        let sel = unsafe { SendMessageW(hwnd, EM_GETSEL, None, None) }.0 as usize;
        TRACE.with_borrow_mut(|t| {
            if let Some(t) = t {
                t.edit = Some((sel & 65535, sel >> 16 & 65535))
            }
        });
        if TRACE.with_borrow(|t| t.as_ref().is_some_and(|t| t.edit_undo.is_some())) {
            // Exercise the native edit control's own undo, without sending a
            // desktop file command or touching the machine's text clipboard.
            let read = || {
                let mut buf = [0u16; 256];
                let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
                String::from_utf16_lossy(&buf[..n as usize])
            };
            let before = read();
            unsafe { SendMessageW(hwnd, WM_CHAR, Some(WPARAM('新' as usize)), Some(LPARAM(1))) };
            let typed = read();
            unsafe { SendMessageW(hwnd, WM_UNDO, None, None) };
            let ok = typed == "新.txt" && read() == before;
            TRACE.with_borrow_mut(|t| t.as_mut().unwrap().edit_undo = Some(ok));
        }
    }
}

fn io(e: std::io::Error) -> String {
    format!("fixture {:?}", e.kind())
}
fn bytes(path: &Path) -> AppResult<Vec<u8>> {
    fs::read(path).map_err(io)
}
fn count(dir: &Path) -> AppResult<usize> {
    fs::read_dir(dir)
        .map_err(io)?
        .try_fold(0, |n, e| e.map(|_| n + 1).map_err(io))
}

struct Ui<'a> {
    p: Probe<'a>,
    root: PathBuf,
}
impl Ui<'_> {
    fn id(&self, path: &Path) -> AppResult<usize> {
        self.p
            .window
            .state
            .borrow()
            .items()
            .iter()
            .position(|i| i.source == path.as_os_str())
            .ok_or_else(|| "missing fixture item".into())
    }
    fn selected(&self, path: &Path) -> AppResult<()> {
        let id = self.id(path)?;
        verify!(self.p.selected() == [id] && self.p.frame(id).focused);
        Ok(())
    }
    fn key(&self, key: VIRTUAL_KEY, mods: &[VIRTUAL_KEY]) -> AppResult<()> {
        let mut before = [0u8; 256];
        unsafe {
            GetKeyboardState(&mut before).map_err(error)?;
            let mut keys = [0u8; 256];
            for key in mods {
                keys[key.0 as usize] = 128
            }
            SetKeyboardState(&keys).map_err(error)?;
            self.p.send(
                if mods.contains(&VK_MENU) {
                    WM_SYSKEYDOWN
                } else {
                    WM_KEYDOWN
                },
                key.0 as usize,
                1,
            );
            SetKeyboardState(&before).map_err(error)?;
        }
        self.p.no_error()
    }

    fn case(
        &self,
        name: &str,
        expect: &str,
        want: &[Command],
        expected_sel: Option<(usize, usize)>,
        run: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<()> {
        let start = Instant::now();
        TRACE.set(Some(Trace::default()));
        let (result, observed) = observe::capture(run);
        let trace = TRACE.take().ok_or("missing trace")?;
        let pic = format!("{name}.png");
        let captured = self.p.capture(&pic);
        let verified = result.and(captured).and_then(|()| {
            verify!(
                observed.calls == want && trace.edit == expected_sel && trace.menu_key.is_none()
            );
            verify!(
                unsafe { GetCapture() }.is_invalid() && unsafe { GetFocus() } == self.p.window.hwnd
            );
            self.p.no_error()
        });
        let status = if verified.is_ok() { "pass" } else { "fail" };
        let why = verified.as_ref().err().map_or("", |s| s.as_str());
        let selected = self.p.selected();
        let dir = fixture::evidence(self.p.dir);
        println!(
            r#"{{"operations":"ui-{name}","expected":"{expect}","expected_calls":"{want:?}","actual":{{"calls":"{:?}","edit_range":"{:?}","edit_undo":"{:?}","paste_enabled":"{:?}","undo_available":"{:?}","selected":{selected:?},"files":{}}},"status":"{status}","reason":{why:?},"ms":{},"evidence":"{dir}/{pic}"}}"#,
            observed.calls,
            trace.edit,
            trace.edit_undo,
            observed.menu.and_then(|menu| menu.paste),
            observed.menu.map(|menu| menu.undo),
            count(&self.root)?,
            start.elapsed().as_millis()
        );
        verified
    }

    fn popup(
        &self,
        mode: Mode,
        system: bool,
        name: &str,
        cmd: Command,
        id: Option<usize>,
    ) -> AppResult<()> {
        self.p.window.start_theme(mode);
        let right = || self.p.right(id, false);
        let native = || {
            probe::exercise(
                self.p.window.hwnd,
                self.p.dir,
                &format!("{name}-native"),
                probe::Action::File(cmd),
                right,
            )
        };
        if crate::menu::presenter::Style::for_mode(mode).is_none() {
            native()
        } else if system {
            probe::drive(
                self.p.dir,
                &format!("{name}-root"),
                Some("system"),
                None,
                native,
            )
        } else {
            let tag = match cmd {
                Copy => "copy",
                Paste => "paste",
                Undo => "undo",
                Redo => "redo",
                _ => return Err("invalid test action".into()),
            };
            probe::drive(self.p.dir, &format!("{name}-menu"), Some(tag), None, right)
        }
    }

    fn popup_key(
        &self,
        mode: Mode,
        name: &str,
        id: Option<usize>,
        cmd: Command,
        enabled: bool,
        edit: Option<&str>,
    ) -> AppResult<()> {
        self.p.window.start_theme(mode);
        TRACE.with_borrow_mut(|t| t.as_mut().unwrap().menu_key = Some(cmd));
        let tag = match cmd {
            Undo => "undo",
            Redo => "redo",
            Rename => "rename",
            PasteLink => "pastelink",
            _ => return Err("无效按键".into()),
        };
        probe::drive(
            self.p.dir,
            &format!("{name}-key"),
            enabled.then_some(tag),
            edit,
            || self.p.right(id, false),
        )
    }

    fn go(&self) -> AppResult<()> {
        let p = &self.p;
        let a = self.root.join("记录.草稿.txt");
        let b = self.root.join("小结.定稿.txt");
        let other = self.root.join("见证.txt");
        let original = bytes(&a)?;
        let start = count(&self.root)?;
        let ctrl = &[VK_CONTROL];
        let stem = "记录.草稿".encode_utf16().count();
        p.click(self.id(&a)?, 0);
        self.case(
            "cancel",
            "F2 Esc keeps path, extension excluded",
            &[],
            Some((0, stem)),
            || {
                probe::drive(p.dir, "cancel", Some("rename"), None, || {
                    self.key(VK_F2, &[])
                })?;
                verify!(bytes(&a)? == original && count(&self.root)? == start);
                self.selected(&a)
            },
        )?;
        self.case(
            "locked",
            "locked file cannot be renamed",
            &[Rename],
            Some((0, stem)),
            || {
                let _lock = fs::File::options()
                    .read(true)
                    .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
                    .open(&a)
                    .map_err(io)?;
                verify!(
                    probe::drive(p.dir, "locked", Some("rename"), Some("改名.txt"), || self
                        .key(VK_F2, &[]))
                    .is_err()
                );
                verify!(bytes(&a)? == original && count(&self.root)? == start);
                self.selected(&a)
            },
        )?;
        self.case(
            "conflict",
            "F2 conflict keeps both files",
            &[Rename],
            Some((0, stem)),
            || {
                verify!(
                    probe::drive(
                        p.dir,
                        "conflict",
                        Some("rename"),
                        Some("见证.txt"),
                        || self.key(VK_F2, &[])
                    )
                    .is_err()
                );
                verify!(bytes(&a)? == original && bytes(&other)? == b"witness");
                self.selected(&a)
            },
        )?;
        self.case(
            "rename",
            "Chinese text committed by EDIT",
            &[Rename],
            Some((0, stem)),
            || {
                probe::drive(
                    p.dir,
                    "rename",
                    Some("rename"),
                    Some("小结.定稿.txt"),
                    || self.key(VK_F2, &[]),
                )?;
                verify!(!a.try_exists().map_err(io)? && bytes(&b)? == original);
                self.selected(&b)
            },
        )?;
        self.case(
            "editor-history",
            "native EDIT restores typed text and preserves the file undo",
            &[],
            Some((0, stem)),
            || {
                TRACE.with_borrow_mut(|t| t.as_mut().unwrap().edit_undo = Some(false));
                probe::drive(p.dir, "editor-history", Some("rename"), None, || {
                    self.key(VK_F2, &[])
                })?;
                verify!(TRACE.with_borrow(|t| t.as_ref().and_then(|t| t.edit_undo)) == Some(true));
                let dir = p.window.state.borrow().root();
                verify!(
                    p.window.files.available(Undo, &[], &dir)
                        && bytes(&b)? == original
                        && !a.try_exists().map_err(io)?
                );
                self.selected(&b)
            },
        )?;
        for (key, cmd, name, path) in [
            (VK_Z, Undo, "keyboard-undo", &a),
            (VK_Y, Redo, "keyboard-redo", &b),
        ] {
            self.case(name, "keyboard reverses own rename", &[cmd], None, || {
                self.key(key, ctrl)?;
                verify!(bytes(path)? == original && count(&self.root)? == start);
                self.selected(path)
            })?;
        }
        for (mode, sys, cmd, name, path) in [
            (Mode::Native, false, Undo, "native-undo", &a),
            (Mode::Builtin, false, Redo, "builtin-redo", &b),
            (Mode::Custom, false, Undo, "custom-undo", &a),
            (Mode::Custom, true, Redo, "system-redo", &b),
        ] {
            self.case(
                name,
                "application history, not Shell undo",
                &[cmd],
                None,
                || {
                    self.popup(mode, sys, name, cmd, None)?;
                    verify!(bytes(path)? == original && count(&self.root)? == start);
                    self.selected(path)
                },
            )?;
        }
        for (cmd, name, path) in [(Undo, "fallback-undo", &a), (Redo, "fallback-redo", &b)] {
            self.case(
                name,
                "unique private history on folder fallback",
                &[cmd],
                None,
                || {
                    TRACE.with_borrow_mut(|t| t.as_mut().unwrap().force_folder = true);
                    self.popup(Mode::Native, false, name, cmd, None)?;
                    verify!(bytes(path)? == original && count(&self.root)? == start);
                    self.selected(path)
                },
            )?;
        }
        self.case(
            "forgotten-history",
            "F5 sees file leave, same file returns: no undo or replay",
            &[],
            None,
            || {
                let prior = p.window.state.borrow().bind(self.id(&b)?);
                let dir = p.window.state.borrow().root();
                verify!(p.window.files.available(Undo, &[], &dir));
                let parked = p.dir.join("temporarily absent.txt");
                fs::rename(&b, &parked).map_err(io)?;
                self.key(VK_F5, &[])?;
                verify!(self.id(&b).is_err() && p.selected().is_empty());
                fs::rename(&parked, &b).map_err(io)?;
                self.key(VK_F5, &[])?;
                verify!(
                    prior.valid()
                        && p.window.state.borrow().bind(self.id(&b)?).version == prior.version
                );
                p.window.start_theme(Mode::Custom);
                probe::drive(p.dir, "forgotten-undo", None, None, || p.right(None, false))?;
                verify!(observe::menu().is_some_and(|menu| !menu.undo));
                verify!(self.key(VK_Z, ctrl).is_err());
                verify!(
                    !a.try_exists().map_err(io)?
                        && bytes(&b)? == original
                        && count(&self.root)? == start
                );
                verify!(p.selected().is_empty());
                Ok(())
            },
        )?;
        self.case(
            "empty-history",
            "view and folder menus reveal no global history; unavailable shortcuts cancel",
            &[],
            None,
            || {
                p.window.start_theme(Mode::Native);
                for (fallback, name) in [(false, "empty-view"), (true, "empty-folder")] {
                    TRACE.with_borrow_mut(|t| t.as_mut().unwrap().force_folder = fallback);
                    probe::exercise(p.window.hwnd, p.dir, name, probe::Action::Cancel, || {
                        p.right(None, false)
                    })?;
                }
                TRACE.with_borrow_mut(|t| t.as_mut().unwrap().force_folder = false);
                for (cmd, mode, name) in [
                    (Undo, Mode::Builtin, "no-undo"),
                    (Redo, Mode::Custom, "no-redo"),
                    (PasteLink, Mode::Builtin, "no-link"),
                ] {
                    self.popup_key(mode, name, None, cmd, false, None)?;
                }
                verify!(bytes(&b)? == original && count(&self.root)? == start);
                Ok(())
            },
        )?;
        p.click(self.id(&b)?, 0);
        self.case(
            "properties",
            "Alt+Enter identified, external dialog withheld",
            &[],
            None,
            || {
                verify!(
                    self.key(VK_RETURN, &[VK_MENU])
                        .is_err_and(|e| e == "隔离检查不打开属性窗口")
                );
                self.selected(&b)
            },
        )?;
        self.case(
            "folder",
            "Ctrl Shift N creates and renames one folder",
            &[Rename],
            Some((0, 5)),
            || {
                probe::drive(p.dir, "folder", Some("folder"), Some("项目.新"), || {
                    self.key(VK_N, &[VK_CONTROL, VK_SHIFT])
                })?;
                let path = self.root.join("项目.新");
                verify!(path.is_dir() && count(&self.root)? == start + 1);
                self.selected(&path)
            },
        )?;
        self.case(
            "folder-cancel",
            "folder names select dotted suffix too",
            &[],
            Some((0, 4)),
            || {
                probe::drive(p.dir, "folder-cancel", Some("rename"), None, || {
                    self.key(VK_F2, &[])
                })?;
                self.selected(&self.root.join("项目.新"))
            },
        )?;
        let folder = self.root.join("项目.新");
        let next = self.root.join("项目.键盘");
        self.case(
            "popup-f2",
            "open built-in menu F2 enters EDIT exactly once",
            &[Rename],
            Some((0, 4)),
            || {
                self.popup_key(
                    Mode::Builtin,
                    "rename",
                    Some(self.id(&folder)?),
                    Rename,
                    true,
                    Some("项目.键盘"),
                )?;
                verify!(!folder.try_exists().map_err(io)? && next.is_dir());
                self.selected(&next)
            },
        )?;
        for (mode, name, cmd, path) in [
            (Mode::Custom, "popup-z", Undo, &folder),
            (Mode::Builtin, "popup-y", Redo, &next),
            (Mode::Builtin, "popup-z-again", Undo, &folder),
        ] {
            self.case(
                name,
                "open popup accelerator uses only application history",
                &[cmd],
                None,
                || {
                    self.popup_key(mode, name, None, cmd, true, None)?;
                    verify!(path.is_dir() && count(&self.root)? == start + 1);
                    self.selected(path)
                },
            )?;
        }
        p.click(self.id(&b)?, 0);
        self.case("copy", "Ctrl C preserves source", &[Copy], None, || {
            self.key(VK_C, ctrl)?;
            verify!(bytes(&b)? == original);
            self.selected(&b)
        })?;
        self.case(
            "single-menu",
            "file selection never adds either paste destination; Esc preserves selection",
            &[],
            None,
            || {
                p.window.start_theme(Mode::Native);
                probe::exercise(
                    p.window.hwnd,
                    p.dir,
                    "single-native",
                    probe::Action::Cancel,
                    || p.right(Some(self.id(&b)?), false),
                )?;
                for (mode, name) in [
                    (Mode::Builtin, "single-builtin"),
                    (Mode::Custom, "single-custom"),
                ] {
                    p.window.start_theme(mode);
                    observe::clear_menu();
                    probe::drive(p.dir, name, None, None, || {
                        p.right(Some(self.id(&b)?), false)
                    })?;
                    verify!(
                        observe::menu()
                            .is_some_and(|menu| { menu.paste.is_none() && menu.link.is_none() })
                    );
                }
                self.selected(&b)
            },
        )?;
        self.case(
            "paste",
            "Ctrl V creates one distinct file",
            &[Paste],
            None,
            || {
                self.key(VK_V, ctrl)?;
                verify!(
                    bytes(&self.root.join("小结.定稿 - 副本.txt"))? == original
                        && bytes(&b)? == original
                );
                verify!(count(&self.root)? == start + 2);
                Ok(())
            },
        )?;
        self.case(
            "shortcut",
            "Ctrl Alt V creates a shortcut",
            &[PasteLink],
            None,
            || {
                self.key(VK_V, &[VK_CONTROL, VK_MENU])?;
                verify!(
                    self.root.join("小结.定稿.txt - 快捷方式.lnk").is_file()
                        && count(&self.root)? == start + 3
                );
                Ok(())
            },
        )?;
        self.case(
            "preview-history",
            "without a recovery container, no global undo after paste",
            &[],
            None,
            || {
                verify!(self.key(VK_Z, ctrl).is_err());
                verify!(bytes(&b)? == original);
                Ok(())
            },
        )?;
        p.click(self.id(&b)?, 0);
        p.ready()?;
        let area = p.frame(self.id(&b)?).icon;
        let pixels = || {
            let mut s = p.window.state.borrow_mut();
            let image = s.canvas.dib.image();
            (area.top..area.bottom)
                .flat_map(|y| (area.left..area.right).map(move |x| (y * image.w + x) as usize))
                .map(|i| image.data[i])
                .collect::<Vec<_>>()
        };
        p.capture("uncut.png")?;
        let full = pixels();
        self.case(
            "cut",
            "Ctrl X fades actual icon and keeps source",
            &[Cut],
            None,
            || {
                self.key(VK_X, ctrl)?;
                p.capture("cut-visible.png")?;
                verify!(
                    p.window.state.borrow().canvas.cut == [self.id(&b)?]
                        && full != pixels()
                        && bytes(&b)? == original
                );
                self.selected(&b)
            },
        )?;
        self.case(
            "cut-escape",
            "Esc restores pixels without clearing selection",
            &[],
            None,
            || {
                self.key(VK_ESCAPE, &[])?;
                p.capture("cut-restored.png")?;
                verify!(
                    p.window.state.borrow().canvas.cut.is_empty()
                        && full == pixels()
                        && bytes(&b)? == original
                );
                self.selected(&b)
            },
        )?;
        for (mode, sys, route) in [
            (Mode::Native, false, "native"),
            (Mode::Builtin, false, "builtin"),
            (Mode::Custom, false, "custom"),
            (Mode::Builtin, true, "via-system"),
        ] {
            let folder = self.root.join(route);
            let name = format!("{route}-multi");
            p.click(self.id(&b)?, 0);
            p.click(self.id(&other)?, 8);
            self.case(
                &name,
                "copy both selected members once",
                &[Copy],
                None,
                || {
                    self.popup(mode, sys, &name, Copy, Some(self.id(&b)?))?;
                    verify!(p.selected().len() == 2 && count(&folder)? == 0);
                    Ok(())
                },
            )?;
            let name = format!("{route}-paste");
            self.case(
                &name,
                "folder paste: two intact copies, sources preserved",
                &[Paste],
                None,
                || {
                    self.popup(mode, sys, &name, Paste, Some(self.id(&folder)?))?;
                    verify!(count(&folder)? == 2);
                    for source in [&b, &other] {
                        verify!(
                            bytes(&folder.join(source.file_name().unwrap()))? == bytes(source)?
                        );
                    }
                    Ok(())
                },
            )?;
        }
        let dest = self.root.join("via-system");
        self.case(
            "popup-link",
            "open custom menu Ctrl Alt V commits each shortcut once",
            &[PasteLink],
            None,
            || {
                self.popup_key(
                    Mode::Custom,
                    "popup-link",
                    Some(self.id(&dest)?),
                    PasteLink,
                    true,
                    None,
                )?;
                verify!(
                    count(&dest)? == 4
                        && dest.join("见证.txt - 快捷方式.lnk").is_file()
                        && dest.join("小结.定稿.txt - 快捷方式.lnk").is_file()
                );
                Ok(())
            },
        )?;
        p.click(self.id(&b)?, 0);
        p.click(self.id(&other)?, 8);
        self.case(
            "popup-f2-disabled",
            "multi-select F2 does not activate an unrelated command",
            &[],
            None,
            || {
                self.popup_key(
                    Mode::Builtin,
                    "multi",
                    Some(self.id(&b)?),
                    Rename,
                    false,
                    None,
                )?;
                verify!(
                    p.selected().len() == 2
                        && bytes(&b)? == original
                        && bytes(&other)? == b"witness"
                );
                Ok(())
            },
        )?;
        self.case(
            "partial-cut",
            "folder paste leaves the conflict staged, names it and never replays the completed item",
            &[Cut, Paste],
            None,
            || {
                let folder = self.root.join("项目.新");
                let keep = folder.join("见证.txt");
                let src = self.root.join("用于移动.txt");
                let dest = folder.join("用于移动.txt");
                let original = crate::snapshot::stamp(src.as_os_str()).ok_or("missing source")?;
                fs::write(&keep, b"occupied").map_err(io)?;
                p.click(self.id(&other)?, 0);
                p.click(self.id(&src)?, 8);
                self.key(VK_X, ctrl)?;
                verify!(p.window.state.borrow().canvas.cut.len() == 2);
                let result = self.popup(
                    Mode::Custom,
                    false,
                    "partial-cut",
                    Paste,
                    Some(self.id(&folder)?),
                );
                verify!(result.is_err_and(|e| e.contains("已跳过重名项") && e.contains("见证.txt")
                    && e.contains("已移动") && e.contains("用于移动.txt") && e.contains("未执行的 1 项")));
                self.selected(&folder)?;
                verify!(p.window.state.borrow().canvas.cut == [self.id(&other)?]);
                self.key(VK_ESCAPE, &[])?;
                verify!(p.window.state.borrow().canvas.cut.is_empty());
                verify!(
                    bytes(&other)? == b"witness"
                        && bytes(&keep)? == b"occupied"
                        && count(&folder)? == 2
                );
                verify!(!src.try_exists().map_err(io)? && bytes(&dest)? == b"move-once");
                verify!(
                    crate::snapshot::stamp(dest.as_os_str())
                        .is_some_and(|after| after.same_file(&original))
                );
                self.selected(&folder)
            },
        )?;
        p.click(self.id(&other)?, 0);
        self.case(
            "no-bin",
            "ordinary preview refuses Delete",
            &[],
            None,
            || {
                verify!(self.key(VK_DELETE, &[]).is_err() && bytes(&other)? == b"witness");
                self.selected(&other)
            },
        )?;
        let substitute = p.dir.join("substitute");
        fs::create_dir(&substitute).map_err(io)?;
        p.window
            .files
            .fixture(&Bound::directory(&substitute)?, false)?;
        self.case(
            "permanent-cancel",
            "Shift Delete substitute refuses without confirmation",
            &[Permanent],
            None,
            || {
                self.key(VK_DELETE, &[VK_SHIFT])?;
                verify!(bytes(&other)? == b"witness" && count(&substitute.join("确认"))? == 0);
                self.selected(&other)
            },
        )?;
        self.case(
            "recycle",
            "Delete moves one fixture to reversible substitute",
            &[Recycle],
            None,
            || {
                self.key(VK_DELETE, &[])?;
                verify!(
                    !other.try_exists().map_err(io)?
                        && bytes(&substitute.join("回收").join("见证.txt"))? == b"witness"
                );
                verify!(p.selected().is_empty());
                Ok(())
            },
        )?;
        let copy = self.root.join("小结.定稿 - 副本.txt");
        let target = self.root.join("回收测试");
        let recycled = substitute.join("回收").join(copy.file_name().unwrap());
        let drag = |right: bool, flags: usize| -> AppResult<()> {
            let bin = Bound::directory(&target)?;
            TRACE.with_borrow_mut(|t| t.as_mut().unwrap().bin = Some(bin));
            let from = center(p.frame(self.id(&copy)?).icon);
            let to = center(p.frame(self.id(&target)?).icon);
            if right {
                p.mouse(WM_RBUTTONDOWN, from, 2);
                p.mouse(WM_RBUTTONUP, to, flags);
            } else {
                p.mouse(WM_LBUTTONDOWN, from, 1);
                p.mouse(WM_LBUTTONUP, to, flags);
            }
            p.no_error()?;
            verify!(count(&target)? == 0 && count(&substitute.join("确认"))? == 0);
            Ok(())
        };
        p.click(self.id(&copy)?, 0);
        self.case(
            "ole-recycle-right",
            "right drag Esc never deletes",
            &[],
            None,
            || {
                drag(true, 0)?;
                verify!(TRACE.with_borrow(|t| t.as_ref().unwrap().right_cancel));
                verify!(bytes(&copy)? == original && !recycled.try_exists().map_err(io)?);
                self.selected(&copy)
            },
        )?;
        self.case(
            "ole-permanent-cancel",
            "Shift drag requires confirmation",
            &[Permanent],
            None,
            || {
                drag(false, 4)?;
                verify!(bytes(&copy)? == original && !recycled.try_exists().map_err(io)?);
                self.selected(&copy)
            },
        )?;
        self.case(
            "ole-recycle",
            "local OLE negotiation dispatches one reversible substitute move",
            &[Recycle],
            None,
            || {
                drag(false, 0)?;
                verify!(
                    !copy.try_exists().map_err(io)?
                        && bytes(&recycled)? == original
                        && bytes(&b)? == original
                );
                verify!(count(&substitute.join("回收"))? == 2 && p.selected().is_empty());
                Ok(())
            },
        )?;
        p.click(self.id(&b)?, 0);
        self.case(
            "replaced",
            "cut replacement refused before paste; disabled menu, no replay or inherited selection",
            &[Cut],
            None,
            || {
                self.key(VK_X, ctrl)?;
                let old = p.dir.join("parked.txt");
                fs::rename(&b, &old).map_err(io)?;
                fs::write(&b, b"new").map_err(io)?;
                let n = count(&self.root)?;
                verify!(
                    self.key(VK_V, ctrl)
                        .is_err_and(|e| e == "当前项目不支持此操作")
                );
                verify!(p.window.state.borrow().canvas.cut.is_empty());
                self.key(VK_F5, &[])?;
                verify!(p.selected().is_empty());
                p.window.start_theme(Mode::Custom);
                probe::drive(p.dir, "stale-paste-disabled", None, None, || {
                    p.right(None, false)
                })?;
                verify!(observe::menu().and_then(|menu| menu.paste) == Some(false));
                verify!(
                    bytes(&b)? == b"new" && bytes(&old)? == original && count(&self.root)? == n
                );
                verify!(p.selected().is_empty() && p.window.state.borrow().canvas.cut.is_empty());
                Ok(())
            },
        )?;
        p.click(self.id(&b)?, 0);
        p.click(self.id(Path::new(COMPUTER))?, 8);
        self.case(
            "mixed",
            "mixed virtual and file selection rejected",
            &[],
            None,
            || {
                verify!(p.selected().len() == 2 && self.key(VK_C, ctrl).is_err());
                verify!(p.selected().len() == 2 && bytes(&b)? == b"new");
                Ok(())
            },
        )
    }
}
const COMPUTER: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
pub fn run() -> AppResult<()> {
    verify!(
        isolated()
            && std::env::args_os()
                .nth(1)
                .is_some_and(|arg| arg == super::menus::process::FILES)
    );
    let dir = fixture::fresh_dir("operations")?;
    let _lease = Bound::directory(&dir)?.lock_directory()?;
    let root = dir.join("desktop");
    fs::create_dir(&root).map_err(io)?;
    let mut items = Vec::new();
    for name in [
        "记录.草稿.txt",
        "见证.txt",
        "用于移动.txt",
        "native",
        "builtin",
        "custom",
        "via-system",
        "回收测试",
    ] {
        let path = root.join(name);
        match name {
            "记录.草稿.txt" => fs::write(&path, b"draft"),
            "见证.txt" => fs::write(&path, b"witness"),
            "用于移动.txt" => fs::write(&path, b"move-once"),
            _ => fs::create_dir(&path),
        }
        .map_err(io)?;
        items.push(Item {
            name: name.into(),
            source: path.into(),
        });
    }
    items.push(Item {
        name: "此电脑".into(),
        source: COMPUTER.into(),
    });
    let window = Window::new(items, false)?;
    window.state.borrow_mut().single_click = false;
    let p = Probe { window, dir: &dir };
    p.show()?;
    p.ready()?;
    println!(
        r#"{{"operations":"ui_environment","hwnd":"owned_preview","input":"private_queue","clipboard":"in_process","recycle":"substitute","permanent":"substitute","properties":"identified_not_launched","ime":"unicode_text_only"}}"#
    );
    Ui { p, root }.go()
}

#[cfg(test)]
pub(crate) fn history_fixture(ops: &crate::operations::Operations, bin: &Bound) -> AppResult<()> {
    verify!(isolated() && !active());
    TRACE.set(Some(Trace {
        bin: Some(bin.clone()),
        ..Default::default()
    }));
    let result = ops.fixture(bin, false);
    TRACE.take();
    result
}

#[cfg(test)]
#[test]
fn history_keys_on_private_desktop() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let dir = fixture::fresh_dir("operations")?;
        let _lease = Bound::directory(&dir)?.lock_directory()?;
        let desktop = dir.join("items");
        let target = dir.join("private-bin");
        fs::create_dir(&desktop).map_err(io)?;
        fs::create_dir(&target).map_err(io)?;
        let path = desktop.join("项目.txt");
        fs::write(&path, b"history").map_err(io)?;
        let item = Bound::capture(&path)?;
        let bin = Bound::directory(&target)?;
        let window = Window::new(
            vec![Item {
                name: "项目.txt".into(),
                source: item.source.clone(),
            }],
            false,
        )?;
        let ui = Ui {
            p: Probe { window, dir: &dir },
            root: desktop,
        };
        ui.p.show()?;
        ui.p.ready()?;
        ui.p.click(ui.id(&path)?, 0);
        let parked = target.join("回收/项目.txt");
        ui.case(
            "history-keys",
            "Ctrl+Z/Y: exact private receipt",
            &[Recycle, Undo, Redo, Undo],
            None,
            || {
                TRACE.with_borrow_mut(|t| t.as_mut().unwrap().bin = Some(bin.clone()));
                let files = &ui.p.window.files;
                files.fixture(&bin, false)?;
                ui.key(VK_DELETE, &[])?;
                for (key, cmd) in [(VK_Z, Undo), (VK_Y, Redo), (VK_Z, Undo)] {
                    verify!(files.history_kind(cmd) == Some(Recycle));
                    ui.key(key, &[VK_CONTROL])?;
                    let restored = cmd == Undo;
                    verify!(item.valid() == restored && ui.id(&path).is_ok() == restored);
                    verify!(bytes(if restored { &path } else { &parked })? == b"history");
                    verify!(parked.try_exists().map_err(io)? != restored);
                }
                Ok(())
            },
        )
    })
}

#[cfg(test)]
#[test]
fn left_drop_recycles_once_without_error() -> AppResult<()> {
    crate::check::menus::private(|| {
        fixture::project_target()?;
        let dir = fixture::fresh_dir("operations")?;
        let _lease = Bound::directory(&dir)?.lock_directory()?;
        let source = dir.join("单项.txt");
        let target = dir.join("回收测试");
        fs::write(&source, b"one reversible move").map_err(io)?;
        fs::create_dir(&target).map_err(io)?;
        let original = crate::snapshot::stamp(source.as_os_str()).ok_or("缺少源文件标识")?;
        let items = [&source, &target]
            .into_iter()
            .map(|path| Item {
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                source: path.as_os_str().into(),
            })
            .collect();
        let window = Window::new(items, false)?;
        window.state.borrow_mut().single_click = false;
        let ui = Ui {
            p: Probe { window, dir: &dir },
            root: dir.clone(),
        };
        let p = &ui.p;
        p.show()?;
        p.ready()?;
        ui.case(
            "left-drop-recycle",
            "one local OLE move, no error or remaining selection",
            &[Recycle],
            None,
            || {
                let bin = Bound::directory(&target)?;
                TRACE.with_borrow_mut(|t| t.as_mut().unwrap().bin = Some(bin.clone()));
                p.window.files.fixture(&bin, false)?;
                let bucket = target.join("回收");
                verify!(count(&bucket)? == 0);
                let from = center(p.frame(ui.id(&source)?).icon);
                let to = center(p.frame(ui.id(&target)?).icon);
                // Cross the drag threshold on release to use local OLE, not a global drag loop.
                p.mouse(WM_LBUTTONDOWN, from, 1);
                ui.selected(&source)?;
                p.mouse(WM_LBUTTONUP, to, 0);
                p.no_error()?;
                verify!(p.selected().is_empty() && !p.window.state.borrow().desktop.dragging());
                verify!(!source.try_exists().map_err(io)? && count(&bucket)? == 1);
                let moved = bucket.join("单项.txt");
                verify!(bytes(&moved)? == b"one reversible move");
                verify!(
                    crate::snapshot::stamp(moved.as_os_str())
                        .is_some_and(|after| after.same_file(&original))
                );
                Ok(())
            },
        )
    })
}
