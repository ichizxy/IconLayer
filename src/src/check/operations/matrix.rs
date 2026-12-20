//! Real owned preview windows and private file engine. Not a live Shell session.
use super::*;
use crate::menu::create::Kind;

#[test]
#[ignore = "Private preview windows require the repository target directory"]
fn preview_native() -> AppResult<()> {
    matrix(Mode::Native, false)
}
#[test]
#[ignore = "Private preview windows require the repository target directory"]
fn preview_native_grouped() -> AppResult<()> {
    matrix(Mode::Native, true)
}
#[test]
#[ignore = "Private preview windows require the repository target directory"]
fn preview_custom() -> AppResult<()> {
    matrix(Mode::Custom, false)
}
#[test]
#[ignore = "Private preview windows require the repository target directory"]
fn preview_custom_grouped() -> AppResult<()> {
    matrix(Mode::Custom, true)
}

fn matrix(mode: Mode, grouped: bool) -> AppResult<()> {
    crate::check::menus::process::private_test(move || {
        fixture::project_target()?;
        let dir = fixture::fresh_dir("file-matrix")?;
        let _lease = Bound::directory(&dir)?.lock_directory()?;
        let root = dir.join("items");
        fs::create_dir(&root).map_err(io)?;
        let mut items = Vec::new();
        for (name, data) in [
            ("固定.txt", "guard"),
            ("原稿.txt", "draft"),
            ("同伴.txt", "pair"),
            ("移动.txt", "move"),
            ("目标", ""),
        ] {
            let path = root.join(name);
            if data.is_empty() {
                fs::create_dir(&path)
            } else {
                fs::write(&path, data)
            }
            .map_err(io)?;
            items.push(Item {
                name: name.into(),
                source: path.into(),
            });
        }
        let window = Window::new(items, false)?;
        window.state.borrow_mut().single_click = false;
        window.start_theme(mode);
        window.preview_rules(grouped)?;
        let p = Probe { window, dir: &dir };
        p.show()?;
        p.ready()?;
        let ui = Ui { p, root };
        let p = &ui.p;
        let guard = ui.root.join("固定.txt");
        let icon = p.frame(ui.id(&guard)?).icon;
        let direct = mode == Mode::Native && !grouped;
        let step = |name: &str,
                    cmd: Command,
                    target: Option<&Path>,
                    edit: Option<&str>|
         -> AppResult<()> {
            let id = target.map(|path| ui.id(path)).transpose()?;
            let cancel = cmd == Rename && edit.is_none();
            let calls = if cancel {
                &[][..]
            } else {
                std::slice::from_ref(&cmd)
            };
            ui.case(
                name,
                "preview file command",
                calls,
                (cmd == Rename).then_some((0, 2)),
                || {
                    TRACE.with_borrow_mut(|t| t.as_mut().unwrap().matrix = Some(grouped));
                    probe::drive(
                        &dir,
                        &format!("{name}-popup"),
                        Some(cmd.tag()),
                        edit,
                        || {
                            if direct {
                                probe::exercise(
                                    p.window.hwnd,
                                    &dir,
                                    &format!("{name}-native"),
                                    probe::Action::File(cmd),
                                    || p.right(id, false),
                                )
                            } else {
                                p.right(id, false)
                            }
                        },
                    )?;
                    verify!(bytes(&guard)? == b"guard" && p.frame(ui.id(&guard)?).icon == icon);
                    Ok(())
                },
            )
        };
        let a = ui.root.join("原稿.txt");
        let b = ui.root.join("改名.txt");
        let pair = ui.root.join("同伴.txt");
        let src = ui.root.join("移动.txt");
        let dest = ui.root.join("目标");
        p.click(ui.id(&a)?, 0);
        step("cancel", Rename, Some(&a), None)?;
        ui.selected(&a)?;
        verify!(
            bytes(&a)? == b"draft"
                && count(&ui.root)? == 5
                && p.window.files.history_kind(Undo).is_none()
        );
        for (name, cmd, current, absent) in [
            ("rename", Rename, &b, &a),
            ("undo", Undo, &a, &b),
            ("redo", Redo, &b, &a),
        ] {
            step(
                name,
                cmd,
                (cmd == Rename).then_some(&a),
                (cmd == Rename).then_some("改名.txt"),
            )?;
            ui.selected(current)?;
            verify!(
                bytes(current)? == b"draft"
                    && !absent.try_exists().map_err(io)?
                    && count(&ui.root)? == 5
            );
        }
        p.click(ui.id(&b)?, 0);
        p.click(ui.id(&pair)?, 8);
        step("copy", Copy, Some(&b), None)?;
        let selected = p.selected();
        verify!(
            selected.len() == 2
                && selected.contains(&ui.id(&b)?)
                && selected.contains(&ui.id(&pair)?)
                && count(&dest)? == 0
        );
        step("paste", Paste, Some(&dest), None)?;
        ui.selected(&dest)?;
        verify!(count(&dest)? == 2);
        step("links", PasteLink, Some(&dest), None)?;
        ui.selected(&dest)?;
        verify!(count(&dest)? == 4);
        for (path, data) in [(&b, "draft"), (&pair, "pair")] {
            let leaf = path.file_name().unwrap();
            let link = dest.join(format!("{} - 快捷方式.lnk", leaf.to_string_lossy()));
            verify!(
                bytes(path)? == data.as_bytes()
                    && bytes(&dest.join(leaf))? == data.as_bytes()
                    && link.is_file()
                    && crate::operations::shortcut_target(&link)? == path.as_path()
            );
        }
        let stamp = crate::snapshot::stamp(src.as_os_str()).ok_or("missing move source")?;
        step("cut", Cut, Some(&src), None)?;
        ui.selected(&src)?;
        verify!(bytes(&src)? == b"move" && p.window.state.borrow().canvas.cut == [ui.id(&src)?]);
        step("move", Paste, Some(&dest), None)?;
        ui.selected(&dest)?;
        let moved = dest.join("移动.txt");
        verify!(
            count(&dest)? == 5
                && count(&ui.root)? == 4
                && !src.try_exists().map_err(io)?
                && ui.id(&src).is_err()
                && bytes(&moved)? == b"move"
                && crate::snapshot::stamp(moved.as_os_str())
                    .is_some_and(|after| after.same_file(&stamp))
                && p.window.state.borrow().canvas.cut.is_empty()
        );
        // The direct preview HMENU lacks the application's quick-create subtree.
        if !direct {
            for (kind, name, stem) in [
                (Kind::Folder, "新建文件夹", 5),
                (Kind::Text("json"), "新建文本文档.json", 6),
            ] {
                let tag = kind.name();
                ui.case(
                    tag,
                    "create once, Esc retains the new item",
                    &[],
                    Some((0, stem)),
                    || {
                        TRACE.with_borrow_mut(|t| t.as_mut().unwrap().matrix = Some(grouped));
                        let before = count(&ui.root)?;
                        probe::drive(&dir, &format!("{tag}-popup"), Some(tag), None, || {
                            p.right(None, false)
                        })?;
                        let path = ui.root.join(name);
                        ui.selected(&path)?;
                        verify!(
                            count(&ui.root)? == before + 1
                                && p.frame(ui.id(&guard)?).icon == icon
                                && bytes(&guard)? == b"guard"
                        );
                        if kind == Kind::Folder {
                            verify!(path.is_dir());
                        } else {
                            verify!(bytes(&path)? == kind.initial());
                        }
                        Ok(())
                    },
                )?;
            }
        }
        Ok(())
    })
}
