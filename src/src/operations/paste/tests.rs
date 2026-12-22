use super::*;
use std::fs;
use windows::Win32::System::Ole::DROPEFFECT_MOVE;

fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn folder(path: &Path) -> AppResult<Bound> {
    fs::create_dir(path).map_err(io)?;
    Bound::directory(path)
}
fn put(path: &Path, data: &[u8]) -> AppResult<Bound> {
    use std::io::Write;
    File::create_new(path)
        .map_err(io)?
        .write_all(data)
        .map_err(io)?;
    Bound::capture(path)
}
fn fixture() -> AppResult<(Operations, PathBuf, Bound)> {
    crate::fixture::project_target()?;
    let root = crate::fixture::fresh_dir("paste-batch")?;
    let target = folder(&root.join("target"))?;
    println!("paste_fixture={}", root.display());
    Ok((Operations::new(HWND::default(), false)?, root, target))
}

fn refuse(_: &File) -> AppResult<()> {
    panic!("unexpected retirement")
}
fn test_policy(choose: &dyn Fn(Question) -> AppResult<Choice>) -> TransferHost<'_> {
    TransferHost {
        volume: &transfer::volume,
        review: choose,
        retire: refuse,
    }
}

#[test]
fn volume_probe_preserves_stale_item_without_writing() -> AppResult<()> {
    let (ops, root, dir) = fixture()?;
    let path = root.join("source.txt");
    let held = root.join("old.txt");
    let source = put(&path, b"original")?;
    let offer = ops.private_offer(std::slice::from_ref(&source), true)?;
    let queried = Cell::new(false);
    let result = ops.run_paste(
        &offer,
        &dir,
        false,
        &|| Ok(()),
        TransferHost {
            volume: &|item| {
                if item == &source {
                    // After the parent check, before the volume handle opens.
                    assert!(!queried.replace(true));
                    fs::rename(&path, &held).map_err(io)?;
                    put(&path, b"replacement")?;
                }
                transfer::volume(item)
            },
            review: &|_| panic!("a stale cut must not reach approval"),
            retire: refuse,
        },
    );
    assert!(queried.get());
    assert_eq!(fs::read(&path).map_err(io)?, b"replacement");
    assert_eq!(fs::read(&held).map_err(io)?, b"original");
    assert_eq!(fs::read_dir(root.join("target")).map_err(io)?.count(), 0);
    let failure = result.unwrap_err();
    assert_eq!(failure.message(), source.validate().unwrap_err().message());
    assert_eq!(failure.diagnostic_code(), "stale_item");
    Ok(())
}

#[test]
fn spare_names_never_displace_an_original_in_either_order() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    for reverse in [false, true] {
        for keep in [false, true] {
            let (ops, root, dir) = fixture()?;
            let target = root.join("target");
            let old = put(&target.join("A.txt"), b"old")?;
            let mut sources = [
                put(&root.join("A.txt"), b"first")?,
                put(&root.join("A (2).txt"), b"second")?,
            ];
            if reverse {
                sources.reverse();
            }
            let offer = ops.private_offer(&sources, false)?;
            let spare = target.join("A (3).txt");
            let out = ops.run_paste(
                &offer,
                &dir,
                false,
                &|| Ok(()),
                test_policy(&|q| {
                    assert!(q.skip && q.title.contains("2 项中有 1 项重名"));
                    assert_eq!(
                        q.text,
                        format!("{}\r\n→ {}", root.join("A.txt").display(), spare.display())
                    );
                    Ok(if keep { Choice::Accept } else { Choice::Skip })
                }),
            )?;
            assert_eq!(
                out,
                Outcome {
                    renamed: usize::from(keep),
                    skipped: usize::from(!keep),
                    ..Outcome::done(1 + usize::from(keep))
                }
            );
            assert!(old.valid() && sources.iter().all(Bound::valid));
            assert_eq!(fs::read(&old.source).map_err(io)?, b"old");
            assert_eq!(fs::read(target.join("A (2).txt")).map_err(io)?, b"second");
            if keep {
                assert_eq!(fs::read(spare).map_err(io)?, b"first");
            } else {
                assert!(vacant(&spare));
                assert_eq!(ops.indexed_paste_targets()[0].0, usize::from(!reverse));
            }
        }
    }
    Ok(())
}

#[test]
fn batch_duplicates_and_same_folder_copies_respect_original_names() -> AppResult<()> {
    let (_, root, dir) = fixture()?;
    folder(&root.join("other"))?;
    let items = [
        put(&root.join("A.txt"), b"first")?,
        put(&root.join("other/a.txt"), b"second")?,
        put(&root.join("A (2).txt"), b"third")?,
        put(&root.join("target/B.txt"), b"local")?,
        put(&root.join("B - 副本.txt"), b"original")?,
    ];
    let (_, plans) = plan(
        &items,
        false,
        &dir,
        false,
        &test_policy(&|_| unreachable!()),
        &Progress::new(None, &|| Ok(())),
    )?;
    let names = [
        "A.txt",
        "a (3).txt",
        "A (2).txt",
        "B - 副本 (2).txt",
        "B - 副本.txt",
    ];
    for (i, name) in names.iter().enumerate() {
        assert_eq!(plans[i].target, root.join("target").join(name));
        assert_eq!(plans[i].action.name == Name::Conflict, i == 1);
    }
    Ok(())
}

#[test]
fn generated_names_keep_native_stems_and_whole_folder_and_shortcut_names() -> AppResult<()> {
    let (_, _, dir) = fixture()?;
    let target = Path::new(&dir.source);
    let archive = put(&target.join("📂.tar.gz"), b"archive")?;
    let hidden = put(&target.join(".gitignore"), b"hidden")?;
    let dotted = folder(&target.join("a.b"))?;
    put(&target.join("📂.tar.gz - 快捷方式.lnk"), b"occupied")?;
    let items = [archive, hidden, dotted];
    let names = |link| -> AppResult<Vec<PathBuf>> {
        let (_, plans) = plan(
            &items,
            false,
            &dir,
            link,
            &test_policy(&|_| unreachable!()),
            &Progress::new(None, &|| Ok(())),
        )?;
        Ok(plans.into_iter().map(|plan| plan.target).collect())
    };
    assert_eq!(
        names(false)?,
        ["📂.tar - 副本.gz", ".gitignore - 副本", "a.b - 副本"].map(|leaf| target.join(leaf))
    );
    assert_eq!(
        names(true)?,
        [
            "📂.tar.gz - 快捷方式 (2).lnk",
            ".gitignore - 快捷方式.lnk",
            "a.b - 快捷方式.lnk"
        ]
        .map(|leaf| target.join(leaf))
    );
    Ok(())
}

#[test]
fn skipped_copy_keeps_the_complete_selection_for_each_new_destination() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, first) = fixture()?;
    let items = [
        put(&root.join("A.txt"), b"a")?,
        put(&root.join("B.txt"), b"b")?,
    ];
    let old = put(&root.join("target/A.txt"), b"old")?;
    ops.execute(
        Command::Copy,
        &items,
        &Bound::directory(&root)?,
        None,
        &|| Ok(()),
    )?;
    let original = ops.offer()?;
    let paste = |dir: &Bound| ops.execute(Command::Paste, &[], dir, None, &|| Ok(()));
    let out = paste(&first)?;
    assert_eq!(
        out,
        Outcome {
            skipped: 1,
            ..Outcome::done(1)
        }
    );
    let report = ops.show_paste_report(&out).unwrap_err();
    assert!(old.valid() && fs::read(root.join("target/B.txt")).map_err(io)? == b"b");
    for name in ["second", "third"] {
        let next = root.join(name);
        assert_eq!(paste(&folder(&next)?)?, Outcome::done(2));
        assert_eq!(fs::read(next.join("A.txt")).map_err(io)?, b"a");
        assert_eq!(fs::read(next.join("B.txt")).map_err(io)?, b"b");
        assert!(original.current() && items.iter().all(Bound::valid));
        assert_eq!(ops.offer()?.items, items);
    }
    assert!(report.contains("已跳过重名项") && !report.contains("再次粘贴只处理"));
    fs::rename(&items[0].source, root.join("parked.txt")).map_err(io)?;
    let replacement = put(&root.join("A.txt"), b"replacement")?;
    assert!(paste(&folder(&root.join("fourth"))?).is_err());
    assert!(replacement.valid() && !root.join("fourth/A.txt").exists());
    Ok(())
}

#[test]
fn skipped_cut_survives_paste_link_until_the_move() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, first) = fixture()?;
    let a = put(&root.join("A.txt"), b"a")?;
    let b = put(&root.join("B.txt"), b"b")?;
    let old = put(&root.join("target/A.txt"), b"old")?;
    let run = |cmd, dir| ops.execute(cmd, &[], dir, None, &|| Ok(()));
    ops.execute(
        Command::Cut,
        &[a.clone(), b.clone()],
        &Bound::directory(&root)?,
        None,
        &|| Ok(()),
    )?;
    let out = run(Command::Paste, &first)?;
    assert_eq!(
        out,
        Outcome {
            skipped: 1,
            ..Outcome::done(1)
        }
    );
    assert!(
        ops.show_paste_report(&out)
            .unwrap_err()
            .contains("再次粘贴只处理未执行的 1 项")
    );
    let replacement = put(&root.join("B.txt"), b"replacement")?;
    let retry = ops.offer()?;
    assert_eq!(retry.items, std::slice::from_ref(&a));
    assert_eq!(run(Command::PasteLink, &first)?, Outcome::done(1));
    let link = ops.paste_targets().pop().unwrap();
    assert_eq!(
        transfer::read_link(Path::new(&link.source))?,
        Path::new(&a.source)
    );
    assert!(a.valid() && retry.current());
    assert_eq!(ops.cut_items(), std::slice::from_ref(&a));
    let next = folder(&root.join("next"))?;
    assert_eq!(run(Command::Paste, &next)?, Outcome::done(1));
    assert!(same(&a, &Bound::capture(&root.join("next/A.txt"))?));
    assert!(same(&b, &Bound::capture(&root.join("target/B.txt"))?));
    assert!(old.valid() && replacement.valid() && !root.join("next/B.txt").exists());
    assert!(!a.valid() && !retry.current() && ops.offer().is_err());
    Ok(())
}

#[test]
fn conflict_and_partial_retry() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, dir) = fixture()?;
    let a = put(&root.join("A.txt"), b"new")?;
    let b = put(&root.join("B.txt"), b"b")?;
    let old = put(&root.join("target/A.txt"), b"old")?;
    let items = [a.clone(), b.clone()];
    let first = ops.private_offer(&items, true)?;
    let out = ops.run_paste(
        &first,
        &dir,
        false,
        &|| Ok(()),
        test_policy(&|q| {
            assert!(q.skip && q.text.contains("A (2).txt") && a.valid() && b.valid());
            Ok(Choice::Skip)
        }),
    )?;
    assert_eq!(
        (out.completed, out.skipped, out.failed, out.uncertain),
        (1, 1, 0, 0)
    );
    let message = ops.show_paste_report(&out).unwrap_err();
    assert!(
        message.contains("已跳过重名项") && message.contains("A.txt") && message.contains("B.txt")
    );
    assert!(old.valid() && a.valid() && !b.valid() && !first.current());
    clipboard::assert_move_receipt(&first, false)?;
    assert_eq!(ops.cut_items(), std::slice::from_ref(&a));
    let b2 = put(&root.join("B.txt"), b"never move")?;
    let retry = ops.offer()?;
    let out = ops.run_paste(
        &retry,
        &dir,
        false,
        &|| Ok(()),
        test_policy(&|_| Ok(Choice::Accept)),
    )?;
    assert_eq!((out.completed, out.renamed), (1, 1));
    assert!(old.valid() && b2.valid() && !a.valid() && !retry.current() && ops.offer().is_err());
    clipboard::assert_move_receipt(&retry, false)?;
    assert!(same(&a, &Bound::capture(&root.join("target/A (2).txt"))?));
    assert!(same(&b, &Bound::capture(&root.join("target/B.txt"))?));
    let report = ops.paste_report.take().unwrap();
    assert!(matches!(&report.items[0].1, Commit::Renamed(dst) if same(dst, &a)));
    Ok(())
}

#[test]
fn cancelled_conflict_and_late_collision() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, dir) = fixture()?;
    let a = put(&root.join("A.txt"), b"new")?;
    let b = put(&root.join("B.txt"), b"b")?;
    let old = put(&root.join("target/A.txt"), b"old")?;
    let group = [b.clone(), a.clone()];
    let cut = ops.private_offer(&group, true)?;
    let out = ops.run_paste(
        &cut,
        &dir,
        false,
        &|| Ok(()),
        test_policy(&|_| Ok(Choice::Cancel)),
    )?;
    assert!(out.cancelled && cut.current() && old.valid() && a.valid() && b.valid());
    assert_eq!(ops.cut_items(), group);
    let new = ops.offer()?;
    let competitor = root.join("target/A (2).txt");
    let out = ops.run_paste(
        &new,
        &dir,
        false,
        &|| Ok(()),
        test_policy(&|_| {
            put(&competitor, b"raced")?;
            Ok(Choice::Accept)
        }),
    )?;
    assert_eq!((out.completed, out.failed), (1, 1));
    assert!(old.valid() && a.valid() && !b.valid());
    assert_eq!(fs::read(&competitor).map_err(io)?, b"raced");
    fs::rename(&a.source, root.join("parked.txt")).map_err(io)?;
    let replacement = put(&root.join("A.txt"), b"replacement")?;
    assert!(ops.offer().is_err() && replacement.valid());
    Ok(())
}

#[test]
fn review_after_skipping_a_move_lists_only_the_remaining_copy() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, dir) = fixture()?;
    let source = put(&root.join("collision.txt"), b"new")?;
    let existing = put(&root.join("target/collision.txt"), b"old")?;
    let tree = folder(&root.join("retained-folder"))?;
    let offer = ops.private_offer(&[source.clone(), tree.clone()], true)?;
    let questions = Cell::new(0);
    let out = ops.run_paste(
        &offer,
        &dir,
        false,
        &|| Ok(()),
        TransferHost {
            volume: &|src| Ok(u64::from(src == &dir)),
            review: &|q| {
                questions.set(questions.get() + 1);
                match questions.get() {
                    1 => {
                        assert!(q.skip && q.text.contains("collision (2).txt"));
                        Ok(Choice::Skip)
                    }
                    2 => {
                        assert!(!q.skip && q.accept == Some("仅复制"));
                        assert!(
                            q.text.contains("retained-folder") && !q.text.contains("collision.txt")
                        );
                        Ok(Choice::Cancel)
                    }
                    _ => panic!("unexpected prompt"),
                }
            },
            retire: refuse,
        },
    )?;
    assert_eq!(questions.get(), 2);
    assert_eq!(out, Outcome::cancelled(2));
    assert!(offer.current() && existing.valid() && source.valid() && tree.valid());
    assert_eq!(ops.cut_items(), offer.items);
    assert!(vacant(&root.join("target/retained-folder")));
    Ok(())
}

#[test]
fn a_failed_effect_read_cannot_rebind_a_replaced_hdrop_path() -> AppResult<()> {
    use windows::Win32::{
        System::Ole::DROPEFFECT_NONE,
        UI::Shell::{CFSTR_PREFERREDDROPEFFECT, SHCreateDataObject},
    };
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, _) = fixture()?;
    let path = root.join("path.txt");
    let original = put(&path, b"A")?;
    let data = unsafe { SHCreateDataObject(None, None, None) }.map_err(crate::shell::error)?;
    crate::ole::set_paths(
        &data,
        std::slice::from_ref(&original.source),
        HWND::default(),
    )?;
    let read = || Ok(data.clone());
    let unknown = || clipboard::signal(&data, CFSTR_PREFERREDDROPEFFECT, DROPEFFECT_NONE.0);
    let restore = || clipboard::signal(&data, CFSTR_PREFERREDDROPEFFECT, DROPEFFECT_MOVE.0);
    unknown()?;
    assert_eq!(
        ops.read_external(|| 21, read).err().as_deref(),
        Some("无法确认剪贴板传输意图")
    );
    fs::rename(&path, root.join("original.txt")).map_err(io)?;
    let replacement = put(&path, b"B")?;
    restore()?;
    if let Ok(retry) = ops.read_external(|| 21, read) {
        panic!(
            "same sequence accepted a stale path; rebound to B: {}",
            same(&retry.items[0], &replacement)
        );
    }
    assert!(replacement.valid() && !original.valid());
    unknown()?;
    assert!(ops.read_external(|| 22, read).is_err());
    restore()?;
    let fresh = ops.read_external(|| 22, || panic!("already captured B"))?;
    assert!(fresh.cut() == Some(true) && same(&fresh.items[0], &replacement));
    Ok(())
}

#[test]
fn external_review_is_complete_and_bound() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, dir) = fixture()?;
    let items = (0..16)
        .map(|n| {
            put(
                &root.join(format!("{} {n}.txt", "verylongpath".repeat(5))),
                &[n],
            )
        })
        .collect::<AppResult<Vec<_>>>()?;
    let external = |clock: fn() -> u32, items: &[Bound]| {
        let data = unsafe { windows::Win32::UI::Shell::SHCreateDataObject(None, None, None) }
            .map_err(crate::shell::error)?;
        let names = items
            .iter()
            .map(|src| src.source.clone())
            .collect::<Vec<_>>();
        crate::ole::set_paths(&data, &names, HWND::default())?;
        clipboard::signal(
            &data,
            windows::Win32::UI::Shell::CFSTR_PREFERREDDROPEFFECT,
            DROPEFFECT_MOVE.0,
        )?;
        ops.read_external(clock, || Ok(data))
    };
    let offer = external(|| 11, &items)?;
    let cancelled = ops.run_paste(
        &offer,
        &dir,
        false,
        &|| Ok(()),
        test_policy(&|_| Ok(Choice::Cancel)),
    )?;
    assert!(cancelled.cancelled && offer.current() && items.iter().all(Bound::valid));
    let retry = ops.read_external(|| 11, || panic!("same sequence must not rebind"))?;
    let reconfirmed = Cell::new(false);
    let result = ops.run_paste(
        &retry,
        &dir,
        false,
        &|| Ok(()),
        test_policy(&|q| {
            reconfirmed.set(true);
            assert!(
                !q.skip && q.text.contains("当前的 16 项") && q.text.encode_utf16().count() > 1200
            );
            for src in &items {
                assert!(q.text.contains(src.source.to_str().unwrap()));
            }
            assert!(q.text.contains(dir.source.to_str().unwrap()));
            Ok(Choice::Accept)
        }),
    )?;
    assert_eq!(result, Outcome::done(16));
    assert!(reconfirmed.get());
    clipboard::assert_move_receipt(&retry, true)?;
    assert!(
        ops.read_external(|| 11, || panic!("consumed sequence"))
            .is_err()
    );
    for src in &items {
        assert!(!src.valid());
        assert!(same(
            src,
            &Bound::capture(
                &root
                    .join("target")
                    .join(Path::new(&src.source).file_name().unwrap())
            )?
        ));
    }
    let old = put(&root.join("new.txt"), b"old")?;
    let lease = external(|| 12, std::slice::from_ref(&old))?;
    let swapped = ops.run_paste(
        &lease,
        &dir,
        false,
        &|| Ok(()),
        test_policy(&|_| {
            fs::rename(&old.source, root.join("original.txt")).map_err(io)?;
            put(&root.join("new.txt"), b"replaced")?;
            Ok(Choice::Accept)
        }),
    );
    assert!(
        swapped.is_err()
            && ops
                .read_external(|| 12, || panic!("revoked sequence"))
                .is_err()
            && !root.join("target/new.txt").exists()
    );
    Ok(())
}

#[test]
fn cancelled_plan_can_paste_elsewhere_without_reselecting() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    for command in [Command::Copy, Command::Cut] {
        let (ops, root, first) = fixture()?;
        let source = Bound::directory(&root)?;
        let other = folder(&root.join("other"))?;
        let a = put(&root.join("A.txt"), b"a")?;
        let b = put(&root.join("B.txt"), b"b")?;
        let old = put(&root.join("target/A.txt"), b"old")?;
        let selection = [a.clone(), b.clone()];
        ops.execute(command, &selection, &source, None, &|| Ok(()))?;
        let offer = ops.offer()?;
        let out = ops.run_paste(
            &offer,
            &first,
            false,
            &|| Ok(()),
            test_policy(&|q| {
                assert!(q.skip);
                Ok(Choice::Cancel)
            }),
        )?;
        assert!(out.cancelled && !out.changed() && offer.current());
        assert!(old.valid() && a.valid() && b.valid() && !root.join("target/B.txt").exists());
        assert!(ops.available(Command::Paste, &[], &other));
        assert_eq!(ops.offer()?.items, selection);
        assert_eq!(crate::ole::clipboard_files(&offer.data)?.len(), 2);
        assert_eq!(
            ops.execute(Command::Paste, &[], &other, None, &|| Ok(()))?,
            Outcome::done(2)
        );
        assert_eq!(fs::read(root.join("other/A.txt")).map_err(io)?, b"a");
        assert_eq!(fs::read(root.join("other/B.txt")).map_err(io)?, b"b");
        assert_eq!(
            (a.valid(), b.valid(), offer.current()),
            if command == Command::Copy {
                (true, true, true)
            } else {
                (false, false, false)
            }
        );
    }
    Ok(())
}

#[test]
fn confirmation_cannot_revive_a_cut_over_a_reentrant_owner() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, dir) = fixture()?;
    let source = Bound::directory(&root)?;
    let a = put(&root.join("A.txt"), b"cut")?;
    let b = put(&root.join("B.txt"), b"new cut")?;
    let old = put(&root.join("target/A.txt"), b"occupied")?;
    for accept in [false, true] {
        ops.execute(
            Command::Cut,
            std::slice::from_ref(&a),
            &source,
            None,
            &|| Ok(()),
        )?;
        let offer = ops.offer()?;
        assert_eq!(crate::ole::clipboard_files(&offer.data)?.len(), 1);
        let out = ops.run_paste(
            &offer,
            &dir,
            false,
            &|| Ok(()),
            test_policy(&|q| {
                assert!(q.skip);
                ops.private_offer(std::slice::from_ref(&b), true)?;
                Ok(if accept {
                    Choice::Accept
                } else {
                    Choice::Cancel
                })
            }),
        )?;
        assert!(out.cancelled && !out.changed() && !offer.current());
        assert!(old.valid() && a.valid() && b.valid() && vacant(&root.join("target/A (2).txt")));
        assert!(crate::ole::clipboard_files(&offer.data).is_err());
        clipboard::assert_move_receipt(&offer, false)?;
        assert_eq!(ops.cut_items(), std::slice::from_ref(&b));
    }
    Ok(())
}

#[test]
fn cancellation_never_revives_replacement_revocation_or_explicit_escape() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, dir) = fixture()?;
    let a = put(&root.join("A.txt"), b"a")?;
    let old = put(&root.join("target/A.txt"), b"old")?;
    let fresh = || ops.private_offer(std::slice::from_ref(&a), true);
    let cut = fresh()?;
    let cross = folder(&root.join("cross"))?;
    let decline = ops.paste_with_volume(&cross, false, &|| Ok(()), &|src| {
        Ok(u64::from(src == &cross))
    })?;
    assert!(decline.cancelled && cut.current() && !root.join("cross/A.txt").exists());
    ops.cancel_cut()?;
    assert!(!cut.current() && ops.offer().is_err());

    let cut = fresh()?;
    let revoked = Cell::new(false);
    let out = ops.run_paste(
        &cut,
        &dir,
        false,
        &|| {
            if revoked.get() {
                Err("permission revoked".into())
            } else {
                Ok(())
            }
        },
        test_policy(&|_| {
            revoked.set(true);
            Ok(Choice::Cancel)
        }),
    )?;
    assert!(out.cancelled && !cut.current() && ops.offer().is_err());

    let cut = fresh()?;
    let out = ops.run_paste(
        &cut,
        &dir,
        false,
        &|| Ok(()),
        test_policy(&|_| {
            fs::rename(&a.source, root.join("parked.txt")).map_err(io)?;
            put(&root.join("A.txt"), b"replacement")?;
            Ok(Choice::Cancel)
        }),
    )?;
    assert!(out.cancelled && !cut.current() && old.valid() && ops.offer().is_err());
    assert_eq!(fs::read(root.join("A.txt")).map_err(io)?, b"replacement");
    assert!(!root.join("target/A (2).txt").exists());
    Ok(())
}

#[test]
fn copy_receipt_and_cross_volume_retirement_gate() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, dir) = fixture()?;
    let a = put(&root.join("A.bin"), &vec![17; 2 * 1024 * 1024 + 7])?;
    let b = put(&root.join("empty"), &[])?;
    let cut = ops.private_offer(std::slice::from_ref(&a), true)?;
    let result = ops.run_paste(
        &cut,
        &dir,
        false,
        &|| Ok(()),
        TransferHost {
            volume: &|src| Ok(u64::from(src == &dir)),
            review: &|q| {
                assert!(q.text.contains("跨卷") && q.accept == Some("确认移动"));
                Ok(Choice::Accept)
            },
            retire: |_| Err("private test: keep original".into()),
        },
    )?;
    let report = ops.paste_report.take().unwrap();
    assert!(
        matches!(&report.items[0].1,Commit::CopiedOnly(dst, reason)
        if dst.valid() && reason == "private test: keep original"),
        "{}",
        report.details()
    );
    assert!(a.valid() && result.completed == 0 && result.failed == 1 && ops.offer().is_err());
    assert_eq!(
        fs::read(root.join("target/A.bin")).map_err(io)?,
        fs::read(&a.source).map_err(io)?
    );
    let copy = ops.private_offer(std::slice::from_ref(&b), false)?;
    let result = ops.execute(Command::Paste, &[], &dir, None, &|| Ok(()))?;
    assert_eq!(
        result,
        Outcome::done(1),
        "{}",
        ops.paste_report.borrow().as_ref().unwrap().details()
    );
    assert!(b.valid() && copy.current() && root.join("target/empty").is_file());
    assert_eq!(
        ops.execute(
            Command::Paste,
            &[],
            &Bound::directory(&root)?,
            None,
            &|| Ok(())
        )?,
        Outcome::done(1)
    );
    assert!(root.join("empty - 副本").exists());
    Ok(())
}

#[test]
fn uncertain_cut_excludes_current_but_keeps_unexecuted_suffix() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, dir) = fixture()?;
    let a = put(&root.join("A.txt"), b"same bytes")?;
    let b = put(&root.join("B.txt"), b"later")?;
    let offer = ops.private_offer(&[a.clone(), b.clone()], true)?;
    let result = ops.run_paste(
        &offer,
        &dir,
        false,
        &|| Ok(()),
        TransferHost {
            volume: &|src| Ok(u64::from(src == &a)),
            review: &|_| Ok(Choice::Accept),
            // A false positive without the postcondition must not count.
            retire: |_| Ok(()),
        },
    )?;
    assert_eq!(
        (
            result.completed,
            result.uncertain,
            result.failed,
            result.unattempted
        ),
        (0, 1, 0, 1)
    );
    assert!(
        ops.show_paste_report(&result)
            .unwrap_err()
            .contains("未尝试：上一项结果未确认")
    );
    assert!(
        a.valid()
            && b.valid()
            && root.join("target/A.txt").is_file()
            && !root.join("target/B.txt").exists()
    );
    assert_eq!(ops.cut_items(), std::slice::from_ref(&b));
    assert_eq!(
        ops.execute(Command::Paste, &[], &dir, None, &|| Ok(()))?,
        Outcome::done(1)
    );
    assert!(a.valid() && same(&b, &Bound::capture(&root.join("target/B.txt"))?));
    Ok(())
}

#[test]
fn folder_scan_and_cancel() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (_, root, dir) = fixture()?;
    let big = folder(&root.join("large"))?;
    let start = std::time::Instant::now();
    for group in 0..5 {
        let leaf = root.join(format!("large/file-{group}"));
        put(&leaf, b"ok")?;
        for n in 0..820 {
            fs::hard_link(&leaf, root.join(format!("large/entry-{group}-{n}"))).map_err(io)?;
        }
    }
    let copied = transfer::copy_folder(
        &big,
        &dir,
        &root.join("target/large"),
        &Progress::new(None, &|| Ok(())),
        |_, _| Ok(transfer::Performed::Aborted),
    )?;
    assert!(
        matches!(copied, Commit::Aborted) && big.valid() && !root.join("target/large").exists()
    );
    println!(
        "pinned 4105 entries in private fixture; cancelled before shell writes; elapsed={:?}",
        start.elapsed()
    );
    let small = folder(&root.join("small"))?;
    folder(&root.join("small/inner"))?;
    put(&root.join("small/inner/check"), b"verifiable")?;
    let copied = transfer::copy_folder(
        &small,
        &dir,
        &root.join("target/small"),
        &Progress::new(None, &|| Ok(())),
        transfer::perform,
    )?;
    assert!(
        matches!(copied,Commit::Done(ref dst) if dst.valid()),
        "{copied:?}"
    );
    assert_eq!(
        fs::read(root.join("target/small/inner/check")).map_err(io)?,
        b"verifiable"
    );
    Ok(())
}

#[test]
fn native_review() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        use windows::Win32::{
            Foundation::*,
            UI::{
                Input::KeyboardAndMouse::{GetActiveWindow, GetFocus},
                WindowsAndMessaging::*,
            },
        };
        thread_local! {
            static CLICK: Cell<i32> = const { Cell::new(0) };
            static SEEN: RefCell<Option<String>> = const {RefCell::new(None)};
            static PICTURE: RefCell<Option<PathBuf>> = const {RefCell::new(None)};
        }
        unsafe extern "system" fn drive(_: HWND, _: u32, timer: usize, _: u32) {
            unsafe {
                let hwnd = GetActiveWindow();
                let Ok(cancel) = GetDlgItem(Some(hwnd), IDCANCEL.0) else {
                    return;
                };
                let _ = KillTimer(None, timer);
                let mut buf = vec![0u16; 64 * 1024];
                let n = GetDlgItemTextW(hwnd, 100, &mut buf);
                if GetFocus() == cancel {
                    SEEN.set(Some(String::from_utf16_lossy(&buf[..n as usize])));
                }
                let mut rect = RECT::default();
                if let Some(path) = PICTURE.take()
                    && GetWindowRect(hwnd, &mut rect).is_ok()
                    && let Ok(mut dib) =
                        crate::pixels::Dib::new(rect.right - rect.left, rect.bottom - rect.top)
                {
                    SendMessageW(
                        hwnd,
                        WM_PRINT,
                        Some(WPARAM(dib.dc.0 as usize)),
                        Some(LPARAM(0x1e)),
                    );
                    let _ = dib.image().save(&path);
                }
                if let Ok(button) = GetDlgItem(Some(hwnd), CLICK.get()) {
                    SendMessageW(button, BM_CLICK, None, None);
                } else {
                    let _ = EndDialog(hwnd, -1);
                }
            }
        }
        let (ops, root, _) = fixture()?;
        for (name, button, want) in [
            ("skip", IDNO, Choice::Skip),
            ("keep", IDYES, Choice::Accept),
            ("cancel", IDCANCEL, Choice::Cancel),
            ("review", IDYES, Choice::Accept),
        ] {
            let text = if name == "review" {
                (0..24)
                    .map(|i| {
                        format!(r"移动：D:\资料\原件 & 文档 {i}.txt")
                            + "\r\n"
                            + &format!(r"→ D:\目标\原件 & 文档 {i}.txt")
                    })
                    .collect::<Vec<_>>()
                    .join("\r\n\r\n")
            } else {
                "D:\\资料\\见证.txt\r\n→ D:\\目标\\见证 (2).txt".to_string()
            };
            PICTURE.set(Some(root.join(format!("{name}.png"))));
            CLICK.set(button.0);
            let timer = unsafe { SetTimer(None, 0, 120, Some(drive)) };
            assert_ne!(timer, 0);
            let result = dialog::show(
                HWND::default(),
                Question {
                    title: if name == "review" {
                        "确认粘贴"
                    } else {
                        "2 项中有 1 项重名 · 保留两者将使用新名称"
                    },
                    text: &text,
                    accept: Some(if name == "review" {
                        "确认移动"
                    } else {
                        "保留两者"
                    }),
                    skip: name != "review",
                },
            );
            let _ = unsafe { KillTimer(None, timer) };
            assert_eq!(result?, want);
            assert_eq!(SEEN.take(), Some(text));
        }
        // Each path alone contributes its share, even on a short checkout or PID.
        const ITEM_COUNT: usize = 16;
        const LONG_TEXT_LIMIT: usize = 1200;
        let min_path_units = LONG_TEXT_LIMIT / ITEM_COUNT + 1;
        let group = (0..ITEM_COUNT)
            .map(|i| {
                let path = |pad: &str| root.join(format!("外来文件 & {pad}{i}.txt"));
                let units = path("").to_string_lossy().encode_utf16().count();
                let padding = "长".repeat(min_path_units.saturating_sub(units));
                put(&path(&padding), b"review")
            })
            .collect::<AppResult<Vec<_>>>()?;
        let text = group
            .iter()
            .map(|item| item.source.to_str().unwrap())
            .collect::<Vec<_>>()
            .join("\r\n");
        assert!(text.encode_utf16().count() > LONG_TEXT_LIMIT);
        assert!(!ops.confirm_recycle_drop(&group));
        for (button, accepted) in [(IDCANCEL, false), (IDYES, true)] {
            PICTURE.set(Some(root.join("recycle-review.png")));
            CLICK.set(button.0);
            let timer = unsafe { SetTimer(None, 0, 120, Some(drive)) };
            assert_ne!(timer, 0);
            let decision = ops.review_recycle_drop(&group, |q| {
                assert_eq!(q.title, format!("将这 {ITEM_COUNT} 项移到回收站？"));
                assert_eq!(q.accept, Some("移到回收站"));
                assert!(!q.skip);
                dialog::show(HWND::default(), q)
            });
            let _ = unsafe { KillTimer(None, timer) };
            assert_eq!(decision, accepted);
            assert_eq!(SEEN.take().as_deref(), Some(text.as_str()));
        }
        assert!(!ops.review_recycle_drop(&group, |_| Err("incomplete".into())));
        assert!(!ops.review_recycle_drop(&group, |_| {
            fs::rename(&group[0].source, root.join("retained")).map_err(io)?;
            put(Path::new(&group[0].source), b"replacement")?;
            Ok(Choice::Accept)
        }));
        Ok(())
    })
}

#[test]
fn cross_volume_private_retention() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        crate::fixture::project_target()?;
        let root = crate::fixture::fresh_dir("operations")?;
        let bin = Bound::directory(&root)?;
        let _guard = bin.lock_directory()?;
        let ops = Operations::new(HWND::default(), false)?;
        crate::check::operations::history_fixture(&ops, &bin)?;
        cross_volume_retention(&ops, &root)
    })
}

fn cross_volume_retention(ops: &Operations, root: &Path) -> AppResult<()> {
    let dir = folder(&root.join("target"))?;
    let original = put(&root.join("original.bin"), b"checked contents")?;
    let tree = folder(&root.join("folder"))?;
    let child = put(&root.join("folder/item"), b"do not retire")?;
    let offer = ops.private_offer(&[original.clone(), tree.clone()], true)?;
    // A simulated second volume; archive the verified handle instead of
    // deleting anything. No recursive source removal, even in a fixture.
    thread_local! { static KEEP: RefCell<Option<PathBuf>> = const {RefCell::new(None)}; }
    let preserved = root.join("retained.bin");
    KEEP.set(Some(preserved.clone()));
    let outcome = ops.run_paste(
        &offer,
        &dir,
        false,
        &|| Ok(()),
        TransferHost {
            volume: &|src| Ok(u64::from(src == &dir)),
            review: &|q| {
                assert!(q.text.contains("仅复制，保留原件") && q.text.contains("original.bin"));
                Ok(Choice::Accept)
            },
            retire: |file| {
                transfer::rename_locked(file, &KEEP.take().ok_or("not authorized")?, &|| Ok(()))
            },
        },
    )?;
    assert_eq!(
        outcome,
        Outcome::done(2),
        "{}",
        ops.paste_report.borrow().as_ref().unwrap().details()
    );
    assert!(
        same(&original, &Bound::capture(&preserved)?)
            && !original.valid()
            && tree.valid()
            && child.valid()
    );
    assert_eq!(
        fs::read(root.join("target/original.bin")).map_err(io)?,
        b"checked contents"
    );
    assert_eq!(
        fs::read(root.join("target/folder/item")).map_err(io)?,
        b"do not retire"
    );
    // Even with a recycle provider the moved file has no safe inverse.
    // The retained folder is nonempty, so it contributes none either.
    assert_eq!(ops.history_kind(Command::Undo), None);
    assert!(ops.offer().is_err());
    Ok(())
}

#[test]
fn revoked_after_first_commit() -> AppResult<()> {
    let _sta = crate::shell::Apartment::enter()?;
    let (ops, root, dir) = fixture()?;
    let a = put(&root.join("A.txt"), b"new")?;
    let b = put(&root.join("B.txt"), b"b")?;
    let offer = ops.private_offer(&[a.clone(), b.clone()], true)?;
    let outcome = ops.run_paste(
        &offer,
        &dir,
        false,
        &|| {
            if a.valid() {
                Ok(())
            } else {
                Err("lease revoked".into())
            }
        },
        test_policy(&|_| panic!("unexpected prompt")),
    )?;
    assert!(outcome.cancelled && outcome.completed == 1 && ops.offer().is_err());
    assert_eq!((outcome.unattempted, outcome.failed), (1, 0));
    assert!(b.valid() && !root.join("target/B.txt").exists());
    assert!(same(&a, &Bound::capture(&root.join("target/A.txt"))?));
    Ok(())
}
