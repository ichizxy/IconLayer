use super::{Command::*, *};
use std::{
    fs::{self, File},
    io::Write,
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
};
use windows::Win32::{System::Ole::DROPEFFECT_MOVE, UI::Shell::CFSTR_PERFORMEDDROPEFFECT};

fn io(_: std::io::Error) -> String {
    "无法准备独立文件操作样本".into()
}
fn put(path: &Path, bytes: &[u8]) -> AppResult<Bound> {
    let mut f = File::create_new(path).map_err(io)?;
    f.write_all(bytes).map_err(io)?;
    drop(f);
    Bound::capture(path)
}
fn has(path: &Path, bytes: &[u8]) -> bool {
    fs::read(path).is_ok_and(|d| d == bytes)
}
fn absent(path: &Path) -> bool {
    path.try_exists().is_ok_and(|e| !e)
}
fn folder(path: PathBuf) -> AppResult<Bound> {
    fs::create_dir(&path).map_err(io)?;
    Bound::directory(&path)
}

fn folder_aborted(base: &Path) -> AppResult<bool> {
    use paste::Commit;
    let ops = Operations::new(HWND::default(), false)?;
    let dir = folder(base.join("aborted"))?;
    let nested = base.join("nested");
    let tree = folder(nested.clone())?;
    folder(nested.join("children"))?;
    let leaf = nested.join("children/leaf.txt");
    put(&leaf, b"child")?;
    let later = put(&base.join("later.txt"), b"must not run")?;
    let mut calls = 0;
    let out = ops.drop_copy_with(
        &[tree.clone(), later.clone()],
        &dir,
        false,
        &|| Ok(()),
        |plan, dir, progress, _| {
            calls += 1;
            if plan.source != tree {
                return Err("取消后仍执行了下一项".into());
            }
            transfer::copy_folder(&plan.source, dir, &plan.target, progress, |_, _| {
                Ok(transfer::Performed::Aborted)
            })
        },
    )?;
    let report = ops.paste_report.take().ok_or("缺少复制报告")?;
    let expected = Outcome {
        cancelled: true,
        uncertain: 1,
        unattempted: 1,
        ..Default::default()
    };
    Ok(out == expected
        && calls == 1
        && matches!(
            report.items.as_slice(),
            [(first, Commit::Aborted), (next, Commit::Unattempted(_))]
                if first.source == tree && first.target == base.join("aborted/nested")
                    && next.source == later
                    && next.target == base.join("aborted/later.txt")
        )
        && tree.valid()
        && has(&leaf, b"child")
        && later.valid()
        && has(&base.join("later.txt"), b"must not run")
        && absent(&base.join("aborted/nested"))
        && absent(&base.join("aborted/later.txt")))
}

#[test]
fn folder_aborted_stops_batch() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    crate::fixture::project_target()?;
    let base = crate::fixture::fresh_dir("folder-aborted")?;
    println!("folder-aborted={}", base.display());
    assert!(folder_aborted(&base)?);
    Ok(())
}

#[test]
fn cut_ids_use_view_order_exact_names_and_full_versions() -> AppResult<()> {
    crate::fixture::project_target()?;
    let root = crate::fixture::fresh_dir("cut-index")?;
    let a = put(&root.join("a.txt"), b"first")?;
    let b = put(&root.join("b.txt"), b"second")?;
    let c = put(&root.join("c.txt"), b"third")?;
    let alias = root.join("alias.txt");
    fs::hard_link(&a.source, &alias).map_err(io)?;
    fs::write(&b.source, b"changed").map_err(io)?;
    let items = [&a.source, alias.as_os_str(), &b.source, &c.source].map(|source| crate::Item {
        name: String::new(),
        source: source.to_owned(),
    });
    let listing = snapshot::Listing::collect(items.map(snapshot::Entry::from_item));
    assert_eq!(listing.version(0), listing.version(1));
    assert_ne!(listing.version(2), b.version);
    assert_eq!(cut_ids(&[c, b, a], &listing), [0, 3]);
    assert!(cut_ids(&[], &listing).is_empty());
    Ok(())
}

// Independent of the interactive checks: no system bin or delete operation.
#[test]
fn recycle_receipt() -> AppResult<()> {
    use windows::Win32::{Foundation::*, UI::Shell::*};
    let _sta = crate::shell::Apartment::enter()?;
    let root = crate::fixture::fresh_dir("bin-commit")?;
    let _lock = Bound::directory(&root)?.lock_directory()?;
    let dir = root.join("bin");
    let bin = folder(dir.clone())?;
    let bucket = transfer::shell_item(&bin)?;
    let source = root.join("recover.txt");
    let victim = put(&source, b"recoverable")?;
    let path = dir.join("moved.txt");
    let other = transfer::shell_item(&put(&dir.join("other.txt"), b"recoverable")?)?;
    let receipt = |hr, dest| erase::recycle_result(&victim, hr, &bucket, dest);

    assert!(receipt(E_ACCESSDENIED, None).is_err());
    assert_eq!(
        receipt(COPYENGINE_S_USER_IGNORED, None)?,
        ResultItem::Cancelled
    );
    assert_eq!(
        receipt(COPYENGINE_E_USER_CANCELLED, None)?,
        ResultItem::Cancelled
    );
    assert!(victim.valid());
    assert_eq!(
        transfer::move_entry(&victim, &bin, &path, &|| Ok(()))?,
        ResultItem::Complete
    );
    let moved = transfer::shell_item(&Bound::capture(&path)?)?;
    for hr in [S_OK, COPYENGINE_S_DONT_PROCESS_CHILDREN] {
        assert_eq!(receipt(hr, Some(&moved))?, ResultItem::Complete);
    }
    for hr in [
        COPYENGINE_S_PENDING,
        COPYENGINE_S_USER_RETRY,
        E_ACCESSDENIED,
    ] {
        assert_eq!(receipt(hr, Some(&moved))?, ResultItem::Uncertain);
    }
    assert_eq!(
        receipt(COPYENGINE_E_USER_CANCELLED, Some(&moved))?,
        ResultItem::Aborted
    );
    assert_eq!(receipt(S_OK, None)?, ResultItem::Uncertain);
    assert_eq!(receipt(S_OK, Some(&other))?, ResultItem::Uncertain);
    let wrong = transfer::shell_item(&Bound::directory(&root)?)?;
    assert_eq!(
        erase::recycle_result(&victim, S_OK, &wrong, Some(&moved))?,
        ResultItem::Uncertain
    );

    let occupant = put(&source, b"replacement")?;
    assert_eq!(receipt(S_OK, Some(&moved))?, ResultItem::Uncertain);
    assert!(occupant.valid() && has(&source, b"replacement") && has(&path, b"recoverable"));
    Ok(())
}

pub fn check() -> AppResult<()> {
    if !crate::session::isolated()
        || std::env::args_os().nth(1).as_deref()
            != Some(std::ffi::OsStr::new(crate::check::menus::process::FILES))
    {
        return Err("文件操作检查仅支持隔离检查进程".into());
    }
    let base = crate::fixture::fresh_dir("operations")?;
    let name = base.file_name().unwrap().to_str().unwrap();
    println!(
        r#"{{"backend":"environment","filesystem":"owned","clipboard":"private IDataObject","recycle":"private move","permanent":"private move","evidence":"target/{name}/"}}"#
    );
    let test = |id: &str, want: &str, ok: bool| -> AppResult<()> {
        let (state, reason) = if ok {
            ("pass", "")
        } else {
            ("fail", "file or outcome mismatch")
        };
        println!(
            r#"{{"backend":"{id}","expected":"{want}","actual":{ok},"status":"{state}","reason":"{reason}","evidence":"target/{name}/"}}"#
        );
        if ok {
            Ok(())
        } else {
            Err(format!("文件操作隔离检查失败：{id}"))
        }
    };
    let a = base.join("source");
    let b = base.join("target");
    let source = folder(a.clone())?;
    let target = folder(b.clone())?;
    let scope = Bound::directory(&base)?;
    let ops = Operations::new(HWND::default(), false)?;
    let run = |cmd, items: &[Bound], dir: &Bound| {
        let value = ops.execute(cmd, items, dir, None, &|| Ok(()));
        match &value {
            Ok(out) => println!(
                r#"{{"file_result":"{cmd:?}","completed":{},"renamed":{},"failed":{},"copied_only":{},"uncertain":{},"skipped":{},"interrupted":{},"unattempted":{},"cancelled":{}}}"#,
                out.completed,
                out.renamed,
                out.failed,
                out.copied_only,
                out.uncertain,
                out.skipped,
                out.interrupted,
                out.unattempted,
                out.cancelled
            ),
            Err(_) => println!(r#"{{"file_result":"{cmd:?}","refused":true}}"#),
        }
        value
    };
    let key = a.join("示例 α.txt");
    let item = put(&key, b"before-copy")?;
    let one = std::slice::from_ref(&item);
    test(
        "preview",
        "no recycle or permanent",
        !ops.available(Recycle, one, &source) && !ops.available(Permanent, one, &source),
    )?;
    let publish = run(Copy, one, &source)?;
    let payload = ops.offer()?;
    let roundtrip = crate::ole::clipboard_files(&payload.data)?;
    test(
        "copy",
        "one bound Shell item",
        publish == Outcome::done(1)
            && !clipboard::preferred(&payload.data)?
            && roundtrip.len() == 1
            && same(&roundtrip[0], &item),
    )?;
    let paste = run(Paste, &[], &target)?;
    test(
        "paste",
        "both files exact",
        paste == Outcome::done(1)
            && has(&key, b"before-copy")
            && has(&b.join("示例 α.txt"), b"before-copy"),
    )?;
    let duplicate = run(Paste, &[], &source)?;
    test(
        "duplicate",
        "one spare name",
        duplicate == Outcome::done(1) && has(&a.join("示例 α - 副本.txt"), b"before-copy"),
    )?;
    let link = run(PasteLink, &[], &target)?;
    let lnk = b.join("示例 α.txt - 快捷方式.lnk");
    test(
        "link",
        "persisted target without activation",
        link == Outcome::done(1) && transfer::read_link(&lnk).is_ok_and(|p| p == key),
    )?;
    run(Cut, one, &source)?;
    let payload = ops.offer()?;
    clipboard::signal(&payload.data, CFSTR_PERFORMEDDROPEFFECT, DROPEFFECT_MOVE.0)?;
    test(
        "receipt",
        "MOVE receipt never removes source",
        clipboard::preferred(&payload.data)? && ops.cut_items() == one && has(&key, b"before-copy"),
    )?;
    ops.cancel_cut()?;
    test(
        "cancel",
        "inactive payload intact original",
        ops.cut_items().is_empty()
            && run(Paste, &[], &target).is_err()
            && crate::ole::clipboard_files(&payload.data).is_err()
            && item.valid(),
    )?;

    run(Cut, one, &source)?;
    fs::rename(&key, a.join("preserved.txt")).map_err(io)?;
    let replacement = put(&key, b"replacement")?;
    let fresh = folder(base.join("empty"))?;
    test(
        "replaced",
        "same path different id rejected",
        run(Paste, &[], &fresh).is_err()
            && has(&key, b"replacement")
            && absent(&base.join("empty/示例 α.txt"))
            && has(&a.join("preserved.txt"), b"before-copy"),
    )?;
    run(Copy, std::slice::from_ref(&replacement), &source)?;
    fs::rename(base.join("empty"), base.join("original")).map_err(io)?;
    let _new = folder(base.join("empty"))?;
    test(
        "destination",
        "replacement directory not written",
        run(Paste, &[], &fresh).is_err() && absent(&base.join("empty/示例 α.txt")),
    )?;

    let moved = put(&a.join("ok.txt"), b"move")?;
    let busy = put(&a.join("held.txt"), b"locked")?;
    let group = [replacement.clone(), moved.clone(), busy.clone()];
    run(Cut, &group, &source)?;
    let lock = File::options()
        .read(true)
        .share_mode(0)
        .open(&busy.source)
        .map_err(io)?;
    let partial = run(Paste, &[], &target)?;
    drop(lock);
    test(
        "partial",
        "one move, one skipped conflict and one locked source",
        partial.completed == 1
            && partial.skipped == 1
            && partial.failed == 1
            && partial.unattempted == 0
            && partial.uncertain == 0
            && has(&key, b"replacement")
            && has(&b.join("示例 α.txt"), b"before-copy")
            && has(&a.join("held.txt"), b"locked")
            && absent(&b.join("held.txt"))
            && absent(&a.join("ok.txt"))
            && has(&b.join("ok.txt"), b"move")
            && same(&moved, &Bound::capture(&b.join("ok.txt"))?),
    )?;
    test(
        "once",
        "only skipped and locked sources may be retried; moved source is retired",
        ops.cut_items() == [replacement.clone(), busy.clone()]
            && run(Paste, &[], &target)?.completed == 1
            && ops.cut_items() == [replacement.clone()]
            && has(&b.join("held.txt"), b"locked")
            && has(&b.join("ok.txt"), b"move")
            && !busy.valid(),
    )?;
    ops.cancel_cut()?;
    let busy = put(&a.join("held.txt"), b"locked")?;

    let branch = a.join("nested");
    let tree = folder(branch.clone())?;
    folder(branch.join("children"))?;
    put(&branch.join("children/leaf.txt"), b"child")?;
    run(Copy, std::slice::from_ref(&tree), &source)?;
    let directory = run(Paste, &[], &target)?;
    test(
        "folder",
        "Shell copies nested tree",
        directory == Outcome::done(1)
            && has(&b.join("nested/children/leaf.txt"), b"child")
            && has(&branch.join("children/leaf.txt"), b"child"),
    )?;
    test(
        "folder-aborted",
        "simulated Shell abort: stop before next item, preserve both sources",
        folder_aborted(&base)?,
    )?;
    // Inject the collision only after validation. Both trees have identical
    // relative paths and lengths; only a post-copy receipt distinguishes them.
    for acknowledge in [false, true] {
        let dir = base.join(if acknowledge {
            "collision"
        } else {
            "unconfirmed"
        });
        let dest = folder(dir.clone())?;
        let expected = dir.join("nested");
        let actual = dir.join("nested (2)");
        let result = transfer::copy_folder(
            &tree,
            &dest,
            &expected,
            &paste::Progress::new(None, &|| Ok(())),
            |_, sink| {
                folder(expected.clone())?;
                folder(expected.join("children"))?;
                put(&expected.join("children/leaf.txt"), b"other")?;
                if acknowledge {
                    let output = folder(actual.clone())?;
                    folder(actual.join("children"))?;
                    put(&actual.join("children/leaf.txt"), b"child")?;
                    unsafe {
                        sink.PostCopyItem(
                            0,
                            &transfer::shell_item(&tree)?,
                            &transfer::shell_item(&dest)?,
                            windows::core::w!("nested"),
                            windows::Win32::Foundation::S_OK,
                            &transfer::shell_item(&output)?,
                        )
                        .map_err(crate::shell::error)?;
                    }
                }
                Ok(transfer::Performed::Finished)
            },
        )?
        .status();
        println!(
            r#"{{"shell_receipt":"simulated","acknowledged":{acknowledge},"result":"{result:?}"}}"#
        );
        test(
            if acknowledge {
                "folder-renamed"
            } else {
                "folder-unconfirmed"
            },
            "late same-shape occupant never counted, only confirmed alternate credited",
            result
                == if acknowledge {
                    ResultItem::Renamed
                } else {
                    ResultItem::Uncertain
                }
                && has(&expected.join("children/leaf.txt"), b"other")
                && has(&branch.join("children/leaf.txt"), b"child")
                && if acknowledge {
                    has(&actual.join("children/leaf.txt"), b"child")
                } else {
                    absent(&actual)
                },
        )?;
    }
    let child = Bound::directory(&branch.join("children"))?;
    let looped = run(Paste, &[], &child)?;
    test(
        "descendant",
        "no copy into descendant",
        looped.failed == 1 && absent(&branch.join("children/nested")),
    )?;
    let transfer_a = put(&a.join("vol-one.txt"), b"one")?;
    let transfer_b = put(&a.join("vol-two.txt"), b"two")?;
    let volume_set = [transfer_a, transfer_b];
    run(Cut, &volume_set, &source)?;
    ops.ownership_changed();
    let rejected = ops.paste_with_volume(&target, false, &|| Ok(()), &|item| {
        Ok(if item == &volume_set[1] { 2 } else { 1 })
    });
    test(
        "volume",
        "declining a cross-volume move leaves the original cut staged",
        rejected.is_ok_and(|out| out.cancelled)
            && has(&a.join("vol-one.txt"), b"one")
            && has(&a.join("vol-two.txt"), b"two")
            && absent(&b.join("vol-one.txt"))
            && absent(&b.join("vol-two.txt"))
            && ops.cut_items() == volume_set,
    )?;
    let lease = ops.offer()?;
    ops.read_external(|| 42, || Ok((*lease.data).clone()))?;
    let moved_all = run(Paste, &[], &target)?;
    put(&a.join("vol-one.txt"), b"later object")?;
    test(
        "external-sequence",
        "simulated clipboard sequence cannot rebind after cut",
        moved_all == Outcome::done(2)
            && ops.clip.external(|| 42).is_some_and(|o| !o.valid(unique))
            && has(&a.join("vol-one.txt"), b"later object")
            && has(&b.join("vol-one.txt"), b"one")
            && has(&b.join("vol-two.txt"), b"two")
            && absent(&a.join("vol-two.txt"))
            && ops.cut_items().is_empty(),
    )?;

    // The UI can reject a stale cut even before dispatch. Exercise the
    // separate race *inside* an accepted Paste, between the group check and
    // the individual source lock, without weakening the UI preflight.
    let race = a.join("in-flight.txt");
    let parked = a.join("prior-source.txt");
    let old = put(&race, b"old")?;
    run(Cut, std::slice::from_ref(&old), &source)?;
    let checks = Cell::new(0);
    let interrupted = ops.execute(Paste, &[], &target, None, &|| {
        checks.set(checks.get() + 1);
        if checks.get() == 3 {
            fs::rename(&race, &parked).map_err(io)?;
            put(&race, b"new")?;
        }
        Ok(())
    })?;
    println!(
        r#"{{"flight":"cut","checks":{},"completed":{},"failed":{},"uncertain":{}}}"#,
        checks.get(),
        interrupted.completed,
        interrupted.failed,
        interrupted.uncertain
    );
    test(
        "in-flight",
        "accepted paste refuses replacement before per-file commit",
        checks.get() == 3
            && interrupted
                == Outcome {
                    failed: 1,
                    ..Default::default()
                }
            && has(&race, b"new")
            && has(&parked, b"old")
            && same(&old, &Bound::capture(&parked)?)
            && absent(&b.join("in-flight.txt"))
            && run(Paste, &[], &target).is_err(),
    )?;

    let nested = Cell::new(false);
    let rename = ops.execute(
        Rename,
        std::slice::from_ref(&busy),
        &source,
        Some("改名.md"),
        &|| {
            if !nested.replace(true) && run(Cut, std::slice::from_ref(&busy), &source).is_ok() {
                return Err("允许重入".into());
            }
            Ok(())
        },
    )?;
    test(
        "rename",
        "one commit no reentry",
        nested.get()
            && rename == Outcome::done(1)
            && has(&a.join("改名.md"), b"locked")
            && absent(&a.join("held.txt")),
    )?;
    let undo = run(Undo, &[], &source)?;
    let redo = run(Redo, &[], &source)?;
    test(
        "history",
        "one safe undo and redo",
        undo == Outcome::done(1) && redo == Outcome::done(1) && has(&a.join("改名.md"), b"locked"),
    )?;
    File::options()
        .append(true)
        .open(a.join("改名.md"))
        .map_err(io)?
        .write_all(b"-edited")
        .map_err(io)?;
    test(
        "invalid-history",
        "external change blocks undo",
        run(Undo, &[], &source).is_err() && has(&a.join("改名.md"), b"locked-edited"),
    )?;

    ops.fixture(&scope, false)?;
    for (step, label) in [
        "recycle-cancel",
        "recycle-uncertain",
        "recycle-revoked",
        "recycle-collision",
        "recycle-denied",
    ]
    .into_iter()
    .enumerate()
    {
        let bucket = base.join(label);
        let bin = folder(bucket.clone())?;
        let group = [0, 1, 2]
            .into_iter()
            .map(|n| put(&a.join(format!("{label}-{n}.txt")), b"untouched"))
            .collect::<AppResult<Vec<_>>>()?;
        let visits = Cell::new(0);
        let revoked = Cell::new(false);
        let out = erase::batch(
            &group,
            &|| {
                if step == 2 && visits.get() == 2 && !revoked.replace(true) {
                    return Err("授权已撤回".into());
                }
                Ok(())
            },
            |src, check| {
                visits.set(visits.get() + 1);
                check()?;
                if visits.get() == 2 {
                    match step {
                        0 => {
                            return erase::recycle_error(
                                windows::Win32::UI::Shell::COPYENGINE_E_USER_CANCELLED,
                                src.valid(),
                            );
                        }
                        1 => return Ok(ResultItem::Uncertain),
                        3 => {
                            return erase::recycle_error(
                                windows::core::HRESULT::from_win32(
                                    windows::Win32::Foundation::ERROR_ALREADY_EXISTS.0,
                                ),
                                src.valid(),
                            );
                        }
                        4 => {
                            return erase::recycle_error(
                                windows::Win32::Foundation::E_ACCESSDENIED,
                                src.valid(),
                            );
                        }
                        _ => {}
                    }
                }
                transfer::move_entry(
                    src,
                    &bin,
                    &bucket.join(Path::new(&src.source).file_name().unwrap()),
                    check,
                )
            },
        );
        let collision = step == 3;
        let expected = Outcome {
            completed: 1 + usize::from(collision),
            failed: usize::from(collision || step == 4),
            uncertain: usize::from(step == 1),
            interrupted: usize::from(step == 0),
            unattempted: if step == 2 {
                2
            } else {
                usize::from(!collision)
            },
            cancelled: step == 0 || step == 2,
            ..Default::default()
        };
        println!(
            r#"{{"recycle_batch":"{label}","dispatches":{},"completed":{},"failed":{},"uncertain":{},"interrupted":{},"unattempted":{},"cancelled":{}}}"#,
            visits.get(),
            out.completed,
            out.failed,
            out.uncertain,
            out.interrupted,
            out.unattempted,
            out.cancelled
        );
        test(
            label,
            if collision {
                "continue only after an identified collision; item 2 is intact"
            } else {
                "private first move only; stop at cancellation, unknown result, revoked lease or denial"
            },
            visits.get() == 2 + usize::from(collision)
                && out == expected
                && same(
                    &group[0],
                    &Bound::capture(&bucket.join(format!("{label}-0.txt")))?,
                )
                && fs::read_dir(&bucket).map_err(io)?.count() == expected.completed
                && group[1].valid()
                && has(Path::new(&group[1].source), b"untouched")
                && if collision {
                    same(
                        &group[2],
                        &Bound::capture(&bucket.join(format!("{label}-2.txt")))?,
                    ) && absent(Path::new(&group[2].source))
                } else {
                    group[2].valid() && has(Path::new(&group[2].source), b"untouched")
                },
        )?;
    }
    let victim = put(&a.join("recover.txt"), b"recoverable")?;
    let text = Operations::confirmation(&[victim.clone(), replacement.clone()])?;
    test(
        "warning",
        "count scope and irreversibility",
        text.contains("2 项")
            && text.contains("不可恢复")
            && text.contains(key.to_str().unwrap())
            && text.contains(a.join("recover.txt").to_str().unwrap()),
    )?;
    let entry = put(&a.join("last.txt"), b"last")?;
    ops.execute(
        Rename,
        std::slice::from_ref(&entry),
        &source,
        Some("prior.txt"),
        &|| Ok(()),
    )?;
    test(
        "history-active",
        "new rename is undoable",
        ops.available(Undo, &[], &source),
    )?;
    let victim_slice = std::slice::from_ref(&victim);
    let result = run(Recycle, victim_slice, &source)?;
    let bin = base.join("回收/recover.txt");
    test(
        "recycle-history",
        "verified recycle supersedes the previous rename",
        ops.history_kind(Undo) == Some(Recycle) && has(&a.join("prior.txt"), b"last"),
    )?;
    test(
        "recycle",
        "exact object in private bin",
        result == Outcome::done(1)
            && absent(&a.join("recover.txt"))
            && has(&bin, b"recoverable")
            && same(&victim, &Bound::capture(&bin)?),
    )?;
    let restore = run(Undo, &[], &source)?;
    test(
        "restore",
        "restore same id exact bytes",
        restore == Outcome::done(1)
            && ops.history_kind(Redo) == Some(Recycle)
            && absent(&bin)
            && victim.valid()
            && has(&a.join("recover.txt"), b"recoverable"),
    )?;
    let cancel = run(Permanent, victim_slice, &source)?;
    test(
        "decline",
        "no action on cancel",
        cancel.cancelled && victim.valid() && absent(&base.join("确认/recover.txt")),
    )?;
    ops.fixture(&scope, true)?;
    test(
        "directory-guard",
        "no recursive permanent action",
        run(Permanent, std::slice::from_ref(&tree), &source).is_err()
            && has(&branch.join("children/leaf.txt"), b"child"),
    )?;
    let confirm = run(Permanent, victim_slice, &source)?;
    test(
        "confirm",
        "simulated approval moves once",
        confirm == Outcome::done(1)
            && absent(&a.join("recover.txt"))
            && has(&base.join("确认/recover.txt"), b"recoverable"),
    )?;
    let seen = Cell::new(false);
    let guarded = ops.execute(
        Permanent,
        std::slice::from_ref(&replacement),
        &source,
        None,
        &|| {
            if seen.replace(true) {
                return Err("确认后取消".into());
            }
            Ok(())
        },
    );
    test(
        "late-cancel",
        "authorization rechecked after confirmation",
        guarded.is_err() && replacement.valid() && has(&key, b"replacement"),
    )?;
    fs::rename(base.join("回收"), base.join("旧回收")).map_err(io)?;
    folder(base.join("回收"))?;
    let unavailable = run(Recycle, std::slice::from_ref(&replacement), &source)?;
    test(
        "missing-bin",
        "no permanent fallback on bin change",
        unavailable.failed == 1
            && has(&key, b"replacement")
            && absent(&base.join("确认/示例 α.txt"))
            && absent(&base.join("回收/示例 α.txt")),
    )?;
    let stage = Cell::new(0);
    let swapped = ops.execute(
        Permanent,
        std::slice::from_ref(&replacement),
        &source,
        None,
        &|| {
            stage.set(stage.get() + 1);
            if stage.get() == 2 {
                fs::rename(&key, a.join("old-victim.txt")).map_err(io)?;
                put(&key, b"substitute")?;
            }
            Ok(())
        },
    );
    test(
        "late-swap",
        "post confirmation replacement preserved",
        swapped.is_err()
            && has(&key, b"substitute")
            && has(&a.join("old-victim.txt"), b"replacement")
            && absent(&base.join("确认/示例 α.txt")),
    )?;

    let path = a.join("foreign.txt");
    let parked = a.join("foreign-initial.txt");
    let old = put(&path, b"A")?;
    let data = foreign_cut(&old)?;
    fs::rename(&path, &parked).map_err(io)?;
    let replacement = put(&path, b"B")?;
    let foreign = ops.read_external(|| 73, || Ok(data))?;
    let first = ops.paste_offer(
        &foreign,
        &target,
        false,
        &|| Ok(()),
        &transfer::volume,
        &|text| ops.prompt("确认移动", text),
    )?;
    let dest = b.join("foreign.txt");
    println!(
        r#"{{"foreign":"first","moved":{},"cancelled":{},"A_preserved":{},"B_at_source":{},"B_at_destination":{}}}"#,
        first.completed,
        first.cancelled,
        has(&parked, b"A"),
        has(&path, b"B"),
        has(&dest, b"B")
    );
    test(
        "foreign-first",
        "CF_HDROP MOVE cannot authorize unseen replacement",
        first.cancelled
            && first.completed == 0
            && same(&old, &Bound::capture(&parked)?)
            && replacement.valid()
            && has(&parked, b"A")
            && has(&path, b"B")
            && absent(&dest),
    )?;
    let changed = a.join("foreign-changed.txt");
    let foreign = ops.read_external(|| 73, || Err("同一剪贴板不能重新绑定路径".into()))?;
    let yes = |text: &str| {
        text.contains("当前的 1 项")
            && text.contains(path.to_str().unwrap())
            && text.contains(b.to_str().unwrap())
    };
    let confirmed = Cell::new(false);
    let stale = ops.paste_offer(
        &foreign,
        &target,
        false,
        &|| Ok(()),
        &transfer::volume,
        &|text| {
            confirmed.set(yes(text));
            fs::rename(&path, &changed).is_ok() && put(&path, b"C").is_ok()
        },
    );
    test(
        "foreign-confirm-swap",
        "replacement during private confirmation rejected",
        confirmed.get()
            && stale.is_err()
            && has(&path, b"C")
            && has(&changed, b"B")
            && has(&parked, b"A")
            && absent(&dest),
    )?;
    let third = Bound::capture(&path)?;
    let foreign = ops.read_external(|| 74, || foreign_cut(&third))?;
    let accepted = ops.paste_offer(
        &foreign,
        &target,
        false,
        &|| Ok(()),
        &transfer::volume,
        &yes,
    )?;
    test(
        "foreign-confirm",
        "fresh offer, explicit simulated approval of one current source and destination",
        accepted == Outcome::done(1)
            && absent(&path)
            && has(&dest, b"C")
            && same(&third, &Bound::capture(&dest)?)
            && has(&changed, b"B")
            && has(&parked, b"A")
            && ops.clip.external(|| 74).is_some_and(|o| !o.valid(unique)),
    )
}

fn foreign_cut(item: &Bound) -> AppResult<windows::Win32::System::Com::IDataObject> {
    use windows::Win32::UI::Shell::{CFSTR_PREFERREDDROPEFFECT, SHCreateDataObject};
    let data = unsafe { SHCreateDataObject(None, None, None) }.map_err(crate::shell::error)?;
    crate::ole::set_paths(&data, std::slice::from_ref(&item.source), HWND::default())?;
    clipboard::signal(&data, CFSTR_PREFERREDDROPEFFECT, DROPEFFECT_MOVE.0)?;
    Ok(data)
}
