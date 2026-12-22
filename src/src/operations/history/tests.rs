use super::*;
use crate::fixture;
use Command::*;
use std::{fs, io::Write};

fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn put(path: &Path, bytes: &[u8]) -> AppResult<Bound> {
    File::create_new(path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(io)?;
    Bound::capture(path)
}
fn folder(path: &Path) -> AppResult<Bound> {
    fs::create_dir(path).map_err(io)?;
    Bound::directory(path)
}

fn sample(test: impl FnOnce(&Operations, &Path, &Bound) -> AppResult<()>) -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let root = fixture::fresh_dir("operations")?;
        let _guard = Bound::directory(&root)?.lock_directory()?;
        let target = folder(&root.join("out"))?;
        let ops = Operations::new(HWND::default(), false)?;
        crate::check::operations::history_fixture(&ops, &Bound::directory(&root)?)?;
        println!("history_fixture={}", root.display());
        test(&ops, &root, &target)
    })
}

#[test]
fn shell_paste_retires_old_undo_without_fabricating_a_receipt() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("operations")?;
        let dir = Bound::directory(&root)?;
        let _guard = dir.lock_directory()?;
        let ops = Operations::new(HWND::default(), false)?;
        let src = put(&root.join("one.txt"), b"keep")?;
        ops.execute(Rename, &[src], &dir, Some("two.txt"), &|| Ok(()))?;
        for (verb, dispatched) in [("copy", true), ("cut", true), ("paste", false)] {
            ops.observe_shell_history(Some(verb), dispatched);
            assert_eq!(ops.history_kind(Undo), Some(Rename));
        }
        ops.observe_shell_history(Some("paste"), true);
        assert_eq!(ops.history_kind(Undo), None);
        assert_eq!(ops.history_kind(Redo), None);
        assert!(exec(&ops, &dir, Undo).is_err());
        assert_eq!(fs::read(root.join("two.txt")).map_err(io)?, b"keep");
        Ok(())
    })
}

#[test]
fn private_recycle_restore() -> AppResult<()> {
    sample(|ops, root, dir| {
        let src = put(&root.join("one.txt"), b"recovery")?;
        let run = |cmd, items: &[Bound]| ops.execute(cmd, items, dir, None, &|| Ok(()));
        assert_eq!(run(Recycle, std::slice::from_ref(&src))?, Outcome::done(1));
        assert_eq!(ops.history_kind(Undo), Some(Recycle));
        assert_eq!(run(Undo, &[])?, Outcome::done(1));
        assert!(src.valid());
        assert_eq!(run(Redo, &[])?, Outcome::done(1));
        assert_eq!(run(Undo, &[])?, Outcome::done(1));
        assert!(src.valid() && fs::read(&src.source).map_err(io)? == b"recovery");
        Ok(())
    })
}

fn exec(ops: &Operations, dir: &Bound, cmd: Command) -> AppResult<Outcome> {
    ops.execute(cmd, &[], dir, None, &|| Ok(()))
        .map_err(String::from)
}

#[test]
fn rename_survives_an_occupied_name_but_not_a_missing_source() -> AppResult<()> {
    sample(|ops, root, dir| {
        let a = root.join("A.txt");
        let b = root.join("B.txt");
        let initial = put(&a, b"original")?;
        let rows = |path: &Path| {
            snapshot::Entry::from_item(crate::Item {
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                source: path.into(),
            })
        };
        ops.execute(
            Rename,
            std::slice::from_ref(&initial),
            dir,
            Some("B.txt"),
            &|| Ok(()),
        )?;
        let temporary = put(&a, b"temporary")?;
        assert!(!ops.available(Undo, &[], dir));
        ops.observe_history(&[rows(&a), rows(&b)]);
        assert_eq!(ops.history_kind(Undo), None);
        assert!(exec(ops, dir, Undo).is_err() && temporary.valid());
        let parked = root.join("parked.txt");
        fs::rename(&a, &parked).map_err(io)?;
        assert_eq!(ops.history_kind(Undo), Some(Rename));
        assert_eq!(exec(ops, dir, Undo)?, Outcome::done(1));
        assert!(initial.valid() && vacant(&b));
        assert_eq!(fs::read(&parked).map_err(io)?, b"temporary");
        assert_eq!(exec(ops, dir, Redo)?, Outcome::done(1));
        fs::rename(&b, &a).map_err(io)?;
        ops.observe_history(&[rows(&a)]);
        fs::rename(&a, &b).map_err(io)?;
        assert!(same(&initial, &Bound::capture(&b)?));
        assert!(exec(ops, dir, Undo).is_err() && vacant(&a));
        Ok(())
    })
}

fn provider_denied(cmd: Command, blocked: usize) -> AppResult<()> {
    use windows::Win32::Foundation::E_ACCESSDENIED;

    sample(|ops, root, dir| {
        let files = [
            put(&root.join("a.txt"), b"a")?,
            put(&root.join("b.txt"), b"bb")?,
            put(&root.join("c.txt"), b"ccc")?,
        ];
        assert_eq!(
            ops.drop_copy(&files, dir, false, &|| Ok(()))?,
            Outcome::done(3)
        );
        let copies = ops.paste_targets();
        let restoring = cmd == Redo;
        if restoring {
            assert_eq!(exec(ops, dir, Undo)?, Outcome::done(3));
        }
        let mut calls = 0;
        let out = replay_with(ops.enter()?, cmd, &|| Ok(()), |step, gate| {
            assert_eq!(matches!(step.action, Action::Restore(..)), restoring);
            calls += 1;
            if calls == blocked + 1 {
                return Ok((
                    erase::recycle_error(E_ACCESSDENIED, step.item.valid())?,
                    None,
                ));
            }
            step.apply(ops, gate)
        })?;
        assert_eq!(calls, blocked + 1, "provider called after access denied");
        assert_eq!(
            out,
            Outcome {
                failed: 1,
                unattempted: files.len() - calls,
                ..Outcome::done(blocked)
            }
        );
        for (index, copy) in copies.iter().enumerate() {
            let expected = if restoring {
                index >= 3 - blocked
            } else {
                index >= blocked
            };
            assert_eq!(copy.valid(), expected);
        }
        let opposite = if restoring { Undo } else { Redo };
        assert!(exec(ops, dir, opposite).is_err());
        assert_eq!(exec(ops, dir, cmd)?, Outcome::done(3 - blocked));
        assert!(copies.iter().all(|copy| copy.valid() == restoring));
        assert_eq!(exec(ops, dir, opposite)?, Outcome::done(3));
        assert!(copies.iter().all(|copy| copy.valid() != restoring));
        assert!(files.iter().all(Bound::valid));
        Ok(())
    })
}

#[test]
fn provider_denied_on_first_recycle() -> AppResult<()> {
    provider_denied(Undo, 0)
}

#[test]
fn provider_denied_on_second_restore() -> AppResult<()> {
    provider_denied(Redo, 1)
}

#[test]
fn collision_continues_but_unconfirmed_recycle_is_never_retried() -> AppResult<()> {
    use windows::{
        Win32::Foundation::{E_ACCESSDENIED, ERROR_FILE_EXISTS},
        core::HRESULT,
    };

    sample(|ops, root, dir| {
        let files = [
            put(&root.join("a.txt"), b"a")?,
            put(&root.join("b.txt"), b"bb")?,
            put(&root.join("c.txt"), b"ccc")?,
        ];
        assert_eq!(
            ops.drop_copy(&files, dir, false, &|| Ok(()))?,
            Outcome::done(3)
        );
        let copies = ops.paste_targets();
        let mut calls = 0;
        let out = replay_with(ops.enter()?, Undo, &|| Ok(()), |step, gate| {
            calls += 1;
            let hr = match calls {
                1 => HRESULT::from_win32(ERROR_FILE_EXISTS.0),
                2 => {
                    // The file moved, but the provider supplied no usable receipt.
                    assert_eq!(step.apply(ops, gate)?.0, ResultItem::Complete);
                    E_ACCESSDENIED
                }
                _ => panic!("provider called after an unconfirmed result"),
            };
            Ok((erase::recycle_error(hr, step.item.valid())?, None))
        })?;
        assert_eq!(
            out,
            Outcome {
                failed: 1,
                uncertain: 1,
                unattempted: 1,
                ..Default::default()
            }
        );
        assert!(copies[0].valid() && !copies[1].valid() && copies[2].valid());
        assert_eq!(exec(ops, dir, Undo)?, Outcome::done(2));
        assert_eq!(exec(ops, dir, Redo)?, Outcome::done(2));
        assert!(copies[0].valid() && !copies[1].valid() && copies[2].valid());
        assert!(files.iter().all(Bound::valid));
        Ok(())
    })
}

#[test]
fn moved_conflict_retries_only_blocked_item() -> AppResult<()> {
    sample(|ops, root, dir| {
        let a = put(&root.join("a.txt"), b"first")?;
        let b = put(&root.join("b.txt"), b"second")?;
        let old = put(&root.join("out/a.txt"), b"collision")?;
        let cut = ops.private_offer(&[a.clone(), b.clone()], true)?;
        let result = ops.paste_offer(&cut, dir, false, &|| Ok(()), &transfer::volume, &|_| true)?;
        assert_eq!((result.completed, result.renamed), (2, 1));
        let moved = ops.paste_targets();
        assert_eq!(moved[0].source, root.join("out/a (2).txt"));
        assert!(same(&a, &moved[0]) && same(&b, &moved[1]));
        let occupant = put(&root.join("a.txt"), b"new")?;
        assert_eq!(ops.history_kind(Undo), Some(Cut));
        assert_eq!(
            exec(ops, dir, Undo)?,
            Outcome {
                completed: 1,
                failed: 1,
                ..Default::default()
            }
        );
        assert!(old.valid() && occupant.valid() && b.valid() && moved[0].valid());
        assert!(exec(ops, dir, Redo).is_err() && exec(ops, dir, Undo).is_err());
        fs::rename(&occupant.source, root.join("safe.txt")).map_err(io)?;
        assert_eq!(exec(ops, dir, Undo)?, Outcome::done(1));
        assert!(a.valid() && b.valid() && old.valid());
        assert_eq!(ops.history_kind(Redo), Some(Cut));
        assert_eq!(exec(ops, dir, Redo)?, Outcome::done(2));
        assert!(old.valid() && moved.iter().all(Bound::valid) && ops.cut_items().is_empty());
        Ok(())
    })
}

#[test]
fn copy_link_drop_and_prior_cut_are_independent() -> AppResult<()> {
    sample(|ops, root, dir| {
        let staged = put(&root.join("staged.txt"), b"cut")?;
        let src = put(&root.join("original.txt"), b"copy")?;
        ops.private_offer(std::slice::from_ref(&staged), true)?;
        for link in [false, true] {
            let kind = if link { PasteLink } else { Copy };
            let copy = ops.drop_copy(std::slice::from_ref(&src), dir, link, &|| Ok(()))?;
            assert_eq!(copy, Outcome::done(1));
            assert_eq!(ops.history_kind(Undo), Some(kind));
            let dst = ops.paste_targets().pop().unwrap();
            let data = fs::read(&dst.source).map_err(io)?;
            assert!(!same(&src, &dst));
            assert_eq!(exec(ops, dir, Undo)?, Outcome::done(1));
            assert!(src.valid() && !dst.valid() && staged.valid());
            assert_eq!(ops.history_kind(Redo), Some(kind));
            assert_eq!(exec(ops, dir, Redo)?, Outcome::done(1));
            assert!(dst.valid() && fs::read(&dst.source).map_err(io)? == data);
            assert_eq!(ops.cut_items(), std::slice::from_ref(&staged));
        }
        Ok(())
    })
}

#[test]
fn committed_copies_only_never_adopt_namesakes() -> AppResult<()> {
    sample(|ops, root, dir| {
        let a = put(&root.join("a.txt"), b"a")?;
        let b = put(&root.join("b.txt"), b"bb")?;
        let c = put(&root.join("c.txt"), b"ccc")?;
        let d = put(&root.join("d.txt"), b"dddd")?;
        let collision = put(&root.join("out/d.txt"), b"skip")?;
        let group = [a, b, c, d];
        ops.private_offer(&group, false)?;
        let out = exec(ops, dir, Paste)?;
        assert_eq!((out.completed, out.skipped, out.failed), (3, 1, 0));
        let copies = ops.paste_targets();
        assert_eq!(copies.len(), 3);
        assert!(ops.show_paste_report(&out).is_err());
        fs::rename(&copies[0].source, root.join("keep.txt")).map_err(io)?;
        let replacement = put(&root.join("out/a.txt"), b"a")?;
        let modified = root.join("out/b.txt");
        let before = modified.metadata().map_err(io)?.modified().map_err(io)?;
        std::thread::sleep(std::time::Duration::from_millis(10));
        fs::write(&modified, b"XX").map_err(io)?;
        File::options()
            .write(true)
            .open(&modified)
            .and_then(|f| f.set_modified(before))
            .map_err(io)?;
        assert_eq!(
            exec(ops, dir, Undo)?,
            Outcome {
                completed: 1,
                failed: 2,
                ..Default::default()
            }
        );
        assert!(replacement.valid() && collision.valid() && group.iter().all(Bound::valid));
        assert!(fs::read(&modified).map_err(io)? == b"XX" && !copies[2].valid());
        assert_eq!(exec(ops, dir, Redo)?, Outcome::done(1));
        assert!(copies[2].valid());
        Ok(())
    })
}

#[test]
fn lease_loss_cancellation_and_clear_never_replay_success() -> AppResult<()> {
    sample(|ops, root, dir| {
        let a = put(&root.join("a.txt"), b"first")?;
        let b = put(&root.join("b.txt"), b"second")?;
        let items = [a, b];
        ops.private_offer(&items, true)?;
        assert_eq!(exec(ops, dir, Paste)?, Outcome::done(2));
        let moved = ops.paste_targets();
        let nested = Cell::new(false);
        let out = ops.execute(Undo, &[], dir, None, &|| {
            if !nested.replace(true) {
                assert!(ops.history_kind(Undo).is_none());
                assert!(exec(ops, dir, Undo).is_err());
            }
            if items[0].valid() {
                Err("revoked".into())
            } else {
                Ok(())
            }
        })?;
        assert_eq!(
            out,
            Outcome {
                completed: 1,
                cancelled: true,
                unattempted: 1,
                ..Default::default()
            }
        );
        assert!(items[0].valid() && moved[1].valid());
        assert_eq!(exec(ops, dir, Undo)?, Outcome::done(1));
        assert_eq!(exec(ops, dir, Redo)?, Outcome::done(2));
        let calls = Cell::new(0);
        let out = ops.execute(Undo, &[], dir, None, &|| {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                ops.clear_history();
            }
            Ok(())
        })?;
        assert!(out.cancelled && !out.changed() && moved.iter().all(Bound::valid));
        assert!(ops.history_kind(Undo).is_none() && ops.history_kind(Redo).is_none());
        Ok(())
    })
}

#[test]
fn late_collision_and_open_writer_are_not_history_targets() -> AppResult<()> {
    sample(|ops, root, dir| {
        let original = put(&root.join("old.txt"), b"receipt")?;
        assert_eq!(
            ops.execute(Recycle, std::slice::from_ref(&original), dir, None, &|| Ok(
                ()
            ))?,
            Outcome::done(1)
        );
        let calls = Cell::new(0);
        let out = ops.execute(Undo, &[], dir, None, &|| {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                put(&root.join("old.txt"), b"occupant")?;
            }
            Ok(())
        })?;
        assert_eq!(
            out,
            Outcome {
                failed: 1,
                ..Outcome::default()
            }
        );
        assert_eq!(fs::read(&original.source).map_err(io)?, b"occupant");
        fs::rename(&original.source, root.join("retained.txt")).map_err(io)?;
        assert_eq!(exec(ops, dir, Undo)?, Outcome::done(1));
        let _writer = File::options()
            .write(true)
            .open(&original.source)
            .map_err(io)?;
        assert!(exec(ops, dir, Redo).is_err() && original.valid());
        Ok(())
    })
}

#[test]
fn changed_directory_tampered_bin_and_parent_replacement_refused() -> AppResult<()> {
    sample(|ops, root, dir| {
        let folder = folder(&root.join("empty"))?;
        let run = |cmd, items: &[Bound]| ops.execute(cmd, items, dir, None, &|| Ok(()));
        ops.private_offer(&[folder], true)?;
        assert_eq!(run(Paste, &[])?, Outcome::done(1));
        assert_eq!(ops.history_kind(Undo), Some(Cut));
        assert_eq!(run(Undo, &[])?, Outcome::done(1));
        assert_eq!(run(Redo, &[])?, Outcome::done(1));
        let added = put(&root.join("out/empty/added.txt"), b"new user data")?;
        assert!(run(Undo, &[]).is_err() && added.valid());
        let removed = put(&root.join("recycled.txt"), b"original")?;
        assert_eq!(run(Recycle, &[removed])?, Outcome::done(1));
        let ticket = root.join("回收/recycled.txt");
        fs::rename(&ticket, root.join("parked")).map_err(io)?;
        let other = put(&ticket, b"original")?;
        assert!(run(Undo, &[]).is_err() && other.valid() && vacant(&root.join("recycled.txt")));
        let parent = root.join("parent");
        fs::create_dir(&parent).map_err(io)?;
        let test = put(&parent.join("sample.txt"), b"version")?;
        ops.private_offer(&[test], true)?;
        assert_eq!(run(Paste, &[])?, Outcome::done(1));
        fs::rename(&parent, root.join("former")).map_err(io)?;
        fs::create_dir(&parent).map_err(io)?;
        assert!(run(Undo, &[]).is_err() && vacant(&parent.join("sample.txt")));
        assert!(root.join("out/sample.txt").is_file());
        Ok(())
    })
}

#[test]
fn rename_survives_cancel_but_not_a_new_commit() -> AppResult<()> {
    sample(|ops, root, dir| {
        let old = put(&root.join("before.txt"), b"name")?;
        let copy = put(&root.join("copy.txt"), b"copy")?;
        let occupied = put(&root.join("out/copy.txt"), b"blocked")?;
        assert_eq!(
            ops.execute(
                Rename,
                std::slice::from_ref(&old),
                dir,
                Some("later.txt"),
                &|| Ok(())
            )?,
            Outcome::done(1)
        );
        let out = ops.execute(
            Permanent,
            std::slice::from_ref(&copy),
            dir,
            None,
            &|| Ok(()),
        )?;
        assert!(out.cancelled && !out.changed());
        let offer = ops.private_offer(std::slice::from_ref(&copy), false)?;
        let out = ops.paste_offer(&offer, dir, false, &|| Ok(()), &transfer::volume, &|_| {
            false
        })?;
        assert!(out.cancelled && !out.changed());
        let out = ops.drop_copy(std::slice::from_ref(&copy), dir, false, &|| Ok(()))?;
        assert_eq!((out.completed, out.skipped, out.failed), (0, 1, 0));
        assert_eq!(ops.history_kind(Undo), Some(Rename));
        assert_eq!(exec(ops, dir, Undo)?, Outcome::done(1));
        assert!(old.valid() && occupied.valid() && copy.valid());
        assert_eq!(ops.history_kind(Redo), Some(Rename));
        assert_eq!(exec(ops, dir, Redo)?, Outcome::done(1));
        let later = Bound::capture(&root.join("later.txt"))?;
        assert_eq!(
            ops.drop_copy(&[later], dir, false, &|| Ok(()))?,
            Outcome::done(1)
        );
        assert_eq!(ops.history_kind(Undo), Some(Copy));
        Ok(())
    })
}

#[test]
fn mixed_cut_and_copied_only_have_distinct_inverses() -> AppResult<()> {
    sample(|ops, root, dir| {
        let moving = put(&root.join("moving.txt"), b"move")?;
        let retained = put(&root.join("retained.txt"), b"copy only")?;
        let offer = ops.private_offer(&[moving.clone(), retained.clone()], true)?;
        let out = ops.paste_offer(
            &offer,
            dir,
            false,
            &|| Ok(()),
            &|item| Ok(u64::from(same(item, &retained))),
            &|_| true,
        )?;
        assert_eq!((out.completed, out.copied_only, out.failed), (1, 1, 1));
        assert_eq!(ops.history_kind(Undo), Some(Paste));
        let targets = ops.paste_targets();
        assert!(same(&moving, &targets[0]) && !same(&retained, &targets[1]));
        assert_eq!(exec(ops, dir, Undo)?, Outcome::done(2));
        assert!(moving.valid() && retained.valid() && targets.iter().all(|b| !b.valid()));
        assert_eq!(ops.history_kind(Redo), Some(Paste));
        assert_eq!(exec(ops, dir, Redo)?, Outcome::done(2));
        assert!(!moving.valid() && retained.valid() && targets.iter().all(Bound::valid));
        Ok(())
    })
}
