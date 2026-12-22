//! Real selection provider, private popup, application rename. The editor's
//! committed filename is supplied here; no Shell verb may be invoked.
use super::*;
use crate::operations::Command;
use std::{fs, io::Write, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Case {
    Cancel,
    Drift,
    Commit,
}

fn choose(
    req: &Request<'_>,
    shell: &Native,
    organized: bool,
    cancel: bool,
    png: &Path,
    validate: &dyn Fn() -> crate::failure::HostResult<()>,
) -> AppResult<Option<original::Pick>> {
    let roots = entries(shell)?;
    let (pos, offset) = (0..roots.len())
        .find_map(|i| match unique(&roots, i) {
            Some((offset, "rename")) if roots[i].enabled => Some((i, offset)),
            _ => None,
        })
        .ok_or("缺少唯一可用的根重命名命令")?;
    let mut path = Vec::new();
    let pick = if !organized && req.mode == Mode::Native {
        if !cancel {
            path.push(pos);
        }
        probe::grouped::drive(req.owner, &path, png, || {
            shell
                .track_original(req, None, validate, &mut Report::default())
                .map_err(String::from)
        })?
    } else {
        let policy = files::Policy::shell(Arrangement::default());
        let mut list = Catalog::session(req, shell, &policy)?;
        let rows = std::mem::take(&mut list.rows);
        let level = if organized {
            let i = rows.iter().position(|r| r.folder).ok_or("整理未生效")?;
            assert_eq!(rows[i].children.len(), 1);
            path.push(i);
            &rows[i].children
        } else {
            &rows
        };
        let index = level
            .iter()
            .position(|r| {
                let Some(id) = r.command else { return false };
                r.enabled()
                    && matches!(list.choices[id], Choice::Native { offset: n, .. } if n == offset)
            })
            .ok_or("未保留根重命名映射")?;
        let expected = level[index].command;
        if !cancel {
            path.push(index);
        }
        let token = {
            let source = RefCell::new(&mut list);
            let load = |page| source.borrow_mut().load(page, req, shell, &policy);
            if req.mode == Mode::Native {
                let close = |page| source.borrow_mut().close(page);
                probe::grouped::drive(req.owner, &path, png, || {
                    mirror::show_session(req.owner, req.at, &rows, &load, &close)
                })?
            } else {
                presenter::management::grouped(req, &rows, &path, png, &load)?
            }
        };
        assert_eq!(token, if cancel { None } else { expected });
        token.map(|id| list.finish(shell, id)).transpose()?
    };
    assert_eq!(pick.is_none(), cancel);
    if let Some(choice) = &pick {
        let original::Pick::Shell(command) = choice else {
            return Err("非 Shell 选择".into());
        };
        assert!(command.is_root(shell));
        assert_eq!(command.offset, offset);
        assert!(command.verb.as_deref() == Some("rename"));
        command.verify(shell)?;
        verify(shell, offset, "rename")?;
    }
    Ok(pick)
}

const SOURCE: &str = "输入 & 示例.txt";
const TARGET: &str = "已确认 乙.txt";
const DATA: &[u8] = b"fixture\0\xff";

fn sample(path: &Path, data: &[u8]) -> AppResult<()> {
    fs::File::create_new(path)
        .and_then(|mut file| file.write_all(data))
        .map_err(|e| e.to_string())
}

fn exercise(owner: HWND, mode: Mode, organized: bool, case: Case) -> AppResult<()> {
    let out = crate::fixture::fresh_dir("shell-rename")?;
    let _pin = Bound::directory(&out)?.lock_directory()?;
    let folder = out.join("items");
    fs::create_dir(&folder).map_err(|e| e.to_string())?;
    let dir = Bound::directory(&folder)?;
    let _items = dir.lock_directory()?;
    let source = folder.join(SOURCE);
    sample(&source, DATA)?;
    let item = Bound::capture(&source)?;
    let req = Request {
        owner,
        mode,
        at: POINT { x: 64, y: 60 },
        dir: &dir,
        ..request(&item)
    };
    let scope = visibility::scope(req.items);
    let session = Session::new(false, false);
    let mut prefs = session.current();
    let key = visibility::standard(scope, "rename", "").key;
    let roots = std::slice::from_ref(&key);
    let group = prefs.create_folder(scope, roots, None, "文件工具")?;
    prefs.move_node(scope, roots, &key, Some(&group), None)?;
    prefs.menu_organization = organized;
    session.commit(prefs)?;
    let operations = Operations::new(owner, false)?;
    let validate = || {
        dir.validate()?;
        item.validate()
    };
    let mut report = Report::default();
    let (shell, pick) = session.in_menu(|| -> AppResult<_> {
        assert_eq!(crate::settings::organized(scope), organized);
        let rename = operations.available(Command::Rename, req.items, req.dir);
        assert!(rename);
        let shell = Native::query_original(&req, rename, None, &mut report, &validate)?;
        assert_ne!(shell.flags & CMF_CANRENAME, 0);
        let pick = choose(
            &req,
            &shell,
            organized,
            case == Case::Cancel,
            &out.join("popup"),
            &validate,
        )?;
        Ok((shell, pick))
    })?;
    validate()?;
    if case == Case::Drift {
        fs::rename(&source, folder.join("held.txt")).map_err(|e| e.to_string())?;
        sample(&source, b"replacement")?;
        assert!(item.validate().is_err());
    }
    let mut calls = 0;
    let result = req.finish_session(
        shell,
        pick,
        crate::menu::original::CommandHost {
            dialog_owner: owner,
            operations: &operations,
            arrangement: &Arrangement::default(),
        },
        &validate,
        |action, root| {
            calls += 1;
            assert_eq!(case, Case::Commit);
            assert!(matches!(action, Action::File(Command::Rename)));
            assert!(std::ptr::eq(root, &dir));
            create::rename(root, &item, TARGET)
        },
        &mut report,
    );
    if case == Case::Drift {
        assert_eq!(result, item.validate());
    } else {
        result?;
    }
    let expected = u8::from(case == Case::Commit);
    assert_eq!((report.count, calls), (expected, expected));
    let files: &[(&str, &[u8])] = match case {
        Case::Commit => {
            assert_eq!((report.dispatch_owner, report.command), ("host", "rename"));
            &[(TARGET, DATA)]
        }
        Case::Cancel => {
            validate()?;
            &[(SOURCE, DATA)]
        }
        Case::Drift => &[(SOURCE, b"replacement"), ("held.txt", DATA)],
    };
    dir.validate()?;
    assert_eq!(
        fs::read_dir(&folder).map_err(|e| e.to_string())?.count(),
        files.len()
    );
    for &(name, data) in files {
        assert_eq!(
            fs::read(folder.join(name)).map_err(|e| e.to_string())?,
            data
        );
    }
    println!("shell-rename {mode:?} organized={organized} case={case:?} calls={calls}");
    Ok(())
}

#[test]
#[ignore = "private non-input desktop, real Shell selection, fixture-only application rename"]
fn private_shell_rename() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::process::private_test(|| {
        shellcheck::with_owner("ShellRename", |owner| {
            for mode in [Mode::Native, Mode::Custom] {
                for organized in [false, true] {
                    for case in [Case::Cancel, Case::Drift, Case::Commit] {
                        exercise(owner, mode, organized, case)?;
                    }
                }
            }
            Ok(())
        })
    })
}
