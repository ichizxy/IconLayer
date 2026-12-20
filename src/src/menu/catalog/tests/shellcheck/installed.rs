//! Aggregate providers stop at a simulated selection. Only the opt-in
//! single-provider roundtrip displays a popup and dispatches its result.
use super::*;
use crate::settings;
use std::io::Write;
mod roundtrip;

const GROUP: &str = "Fixture commands";

// Never recursively clean the work tree or remove unexpected entries.
struct Repo(std::path::PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let mut failed = false;
        for result in std::iter::once(std::fs::remove_file(self.0.join("HEAD"))).chain(
            ["refs/tags", "refs/heads", "refs", "objects", ""]
                .map(|name| std::fs::remove_dir(self.0.join(name))),
        ) {
            failed |= result.is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound);
        }
        if failed {
            eprintln!("fixture_repo_cleanup_failed");
            assert!(std::thread::panicking(), "临时仓库清理失败");
        }
    }
}

#[test]
#[ignore = "installed 7-Zip; private desktop, disposable repository, selection only"]
fn private_installed_reopen() -> AppResult<()> {
    private("installed-reopen", |base, out| {
        // Empty work tree without inheriting the enclosing repository,
        // running Git, installing templates or changing any user settings.
        let git = out.join(".git");
        std::fs::create_dir(&git).map_err(|e| e.to_string())?;
        let _repo = Repo(git.clone());
        (|| -> std::io::Result<()> {
            for name in ["objects", "refs", "refs/heads", "refs/tags"] {
                std::fs::create_dir(git.join(name))?;
            }
            std::fs::write(git.join("HEAD"), b"ref: refs/heads/main\n")
        })()
        .map_err(|e| e.to_string())?;
        let file = create::in_directory(create::Kind::Text("txt"), base.dir)?;
        let path = out.join("empty.zip");
        // Empty end-of-central-directory record, no entries or comment.
        let mut end = [0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        std::fs::File::create_new(&path)
            .and_then(|mut zip| zip.write_all(&end))
            .map_err(|e| e.to_string())?;
        let zip = base.dir.child(&path)?;
        let mut failures = 0;
        for (kind, item, target) in [
            ("folder", &base.items[0], Target::Compress),
            ("file", &file, Target::Compress),
            ("zip", &zip, Target::Extract),
        ] {
            // File and ZIP may share a scope; start each without copy rules.
            let session = Session::new(false, false);
            for organized in [false, true] {
                let mut prefs = session.current();
                prefs.menu_organization = organized;
                if organized {
                    let scope = visibility::scope(std::slice::from_ref(item));
                    let copy = visibility::standard(scope, "copy", "").key;
                    let roots = std::slice::from_ref(&copy);
                    let folder = prefs.create_folder(scope, roots, None, GROUP)?;
                    prefs.move_node(scope, roots, &copy, Some(&folder), None)?;
                }
                session.commit(prefs)?;
                for mode in Mode::ALL {
                    let req = Request {
                        owner: base.owner,
                        layer: false,
                        at: base.at,
                        dir: base.dir,
                        mode,
                        ..request(item)
                    };
                    println!("sample={kind} mode={mode:?} organized={organized}");
                    if session
                        .in_menu(|| check_session(&req, organized, target))
                        .is_err()
                    {
                        failures += 1;
                        println!("selection_failed=1 invoked=0");
                    }
                    item.validate()?;
                }
            }
        }
        assert_eq!(failures, 0, "定向选择失败");
        Ok(())
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Archive {
    CompressZip,
    Compress7z,
    ExtractHere,
}

#[derive(Clone, Copy)]
enum Target {
    Compress,
    Extract,
    Exact(Archive),
}

impl Target {
    // Only the single-provider fixture can ignore the submenu caption.
    fn page(self, label: &str) -> bool {
        matches!(self, Self::Exact(_)) || label.to_ascii_lowercase().contains("7-zip")
    }
}

fn archive(verb: Option<&str>) -> Option<Archive> {
    // canonical() already folds ASCII case. Never infer from a caption
    // or a prefix (e.g. CompressToZipEmail).
    match verb? {
        "sevenzipcompresstozip" => Some(Archive::CompressZip),
        "sevenzipcompressto7z" => Some(Archive::Compress7z),
        "sevenzipextracthere" => Some(Archive::ExtractHere),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Selected {
    offset: u32,
    named: Archive,
}

struct Preflight {
    pick: original::Pick,
    selected: Selected,
    path: Vec<usize>,
}

fn choose<T: Copy>(
    shell: &Native,
    target: Target,
    candidates: &[(T, u32)],
) -> AppResult<(T, Selected)> {
    let mut counts = [0usize; 3];
    let mut matched = [None; 3];
    for &(token, offset) in candidates {
        if let Some(action) = archive(canonical(&shell.context, offset).as_deref()) {
            counts[action as usize] += 1;
            matched[action as usize] = Some((
                token,
                Selected {
                    offset,
                    named: action,
                },
            ));
        }
    }
    let [compress_zip, compress_7z, extract_here] = counts;
    println!("compress_zip={compress_zip} compress_7z={compress_7z} extract_here={extract_here}");
    let unique =
        |action: Archive| matched[action as usize].filter(|_| counts[action as usize] == 1);
    match target {
        Target::Compress => unique(Archive::CompressZip).or_else(|| unique(Archive::Compress7z)),
        Target::Extract => unique(Archive::ExtractHere),
        Target::Exact(action) => unique(action),
    }
    .ok_or_else(|| "缺少唯一的目标规范动作".into())
}

fn check_session(req: &Request<'_>, organized: bool, target: Target) -> AppResult<()> {
    let scope = visibility::scope(req.items);
    assert_eq!(settings::has_menu_rules(scope), organized);
    assert_eq!(settings::organized(scope), organized);
    let item = &req.items[0];
    let shell = Native::query_original(req, false, None, &mut Report::default(), &|| {
        item.validate()
    })?;
    let policy = files::Policy::shell(Arrangement::default());
    let Preflight {
        pick,
        selected: Selected { offset, named },
        ..
    } = if req.mode == Mode::Native && !organized {
        direct(&shell, target)?
    } else {
        projected(&shell, req, &policy, organized, target)?
    };
    let original::Pick::Shell(command) = pick else {
        return Err("子菜单选择未映射到 Shell".into());
    };
    assert_eq!(command.offset, offset);
    command.verify(&shell)?;
    files::guard(&shell, offset, &policy)?;
    assert_eq!(archive(command.verb.as_deref()), Some(named));
    println!(
        "archive_visits=2 verified_selection=1 canonical=true named_selection={named:?} invoked=0"
    );
    Ok(())
}

// Counts are entrance observations, not attribution or proof of execution.
fn entrances<'a>(labels: impl Iterator<Item = &'a str>) {
    let mut counts = [0; 3];
    for label in labels {
        let text = label.to_ascii_lowercase();
        for (i, tag) in ["everything", "git", "火绒"].into_iter().enumerate() {
            counts[i] += usize::from(text.contains(tag));
        }
    }
    let [everything, git, huorong] = counts;
    println!("enabled_root_labels everything={everything} git={git} huorong={huorong}");
}

fn branch(
    list: &Catalog,
    shell: &Native,
    organized: bool,
    target: Target,
) -> AppResult<(usize, Vec<usize>)> {
    let mut path = Vec::new();
    let group = list
        .rows
        .iter()
        .enumerate()
        .find(|(_, r)| r.folder && r.label == GROUP);
    assert_eq!(group.is_some(), organized);
    let mut roots = list.rows.as_slice();
    if let Some((pos, group)) = group {
        assert_eq!(group.children.len(), 1);
        if matches!(target, Target::Exact(_)) {
            path.push(pos);
            roots = &group.children;
        } else {
            let token = group.children[0].command.ok_or("缺少分组命令")?;
            assert!(matches!(
                list.resolve(shell, token)?,
                Choice::Native { verb: "copy", .. }
            ));
        }
    }
    entrances(
        list.rows
            .iter()
            .filter(|r| r.enabled())
            .map(|r| r.label.as_str()),
    );
    let mut pages = roots.iter().enumerate().filter_map(|(pos, r)| {
        (r.enabled() && target.page(&r.label))
            .then_some(r.lazy)
            .flatten()
            .map(|page| (pos, page))
    });
    let (pos, page) = pages.next().ok_or("未投影压缩子菜单")?;
    assert!(pages.next().is_none());
    path.push(pos);
    Ok((page, path))
}

fn leaf(
    list: &Catalog,
    rows: &[Row],
    shell: &Native,
    policy: &files::Policy,
    target: Target,
) -> AppResult<((usize, usize), Selected)> {
    let mut verified = Vec::new();
    for (pos, token) in rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.enabled())
        .filter_map(|(pos, r)| r.command.map(|token| (pos, token)))
    {
        if let Choice::Native { offset, .. } = list.resolve(shell, token)? {
            files::guard(shell, offset, policy)?;
            verified.push(((pos, token), offset));
        }
    }
    println!("projected_verified={}", verified.len());
    choose(shell, target, &verified)
}

fn projected(
    shell: &Native,
    req: &Request<'_>,
    policy: &files::Policy,
    organized: bool,
    target: Target,
) -> AppResult<Preflight> {
    let mut list = Catalog::session(req, shell, policy)?;
    let (page, mut path) = branch(&list, shell, organized, target)?;
    let visit = |list: &mut Catalog| {
        let rows = list.load(page, req, shell, policy)?;
        leaf(list, &rows, shell, policy, target)
    };
    let ((_, old), first) = visit(&mut list)?;
    list.close(page)?;
    assert!(list.resolve(shell, old).is_err());
    let ((pos, token), current) = visit(&mut list)?;
    assert!(list.resolve(shell, old).is_err());
    assert_eq!(first.named, current.named);
    path.push(pos);
    Ok(Preflight {
        pick: list.finish(shell, token)?,
        selected: current,
        path,
    })
}

fn direct(shell: &Native, target: Target) -> AppResult<Preflight> {
    let selection = original::Selection::new(shell, None)?;
    let provider = Provider::new(&shell.context);
    // Pair each provider notification even when reading a page fails.
    let visit = |menu: HMENU, pos: usize, body: &dyn Fn() -> AppResult<([usize; 2], Selected)>| {
        let w = WPARAM(menu.0 as _);
        selection.initialize(menu, || {
            provider.message(WM_INITMENUPOPUP, w, LPARAM(pos as _))
        });
        let result = body();
        selection.closing(menu);
        if unsafe { IsMenu(menu) }.as_bool() {
            provider.message(WM_UNINITMENUPOPUP, w, LPARAM(0));
        }
        selection.closed(menu);
        result
    };
    let root = shell.popup.0;
    let (path, selected) = visit(root, 0, &|| {
        let mut last: Option<([usize; 2], Selected)> = None;
        for round in 0..2 {
            let rows = entries(shell)?;
            if round == 0 {
                entrances(rows.iter().filter(|r| r.enabled).map(|r| r.name.as_str()));
            }
            let mut pages = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.enabled && !r.child.is_invalid() && target.page(&r.name));
            let (pos, row) = pages.next().ok_or("未找到原始压缩子菜单")?;
            assert!(pages.next().is_none());
            let popup = pos | ((MF_POPUP.0 as usize) << 16);
            selection.selected(WPARAM(popup), LPARAM(root.0 as _));
            let (path, current) = visit(row.child, pos, &|| {
                let children = level(row.child, &shell.context, shell.count)?;
                let candidates: Vec<_> = children
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.enabled && r.child.is_invalid() && !r.special)
                    .filter_map(|(index, r)| r.offset.map(|offset| (index, offset)))
                    .collect();
                let (index, current) = choose(shell, target, &candidates)?;
                selection.selected(
                    WPARAM((FIRST + current.offset) as _),
                    LPARAM(row.child.0 as _),
                );
                Ok(([pos, index], current))
            })?;
            if last.is_some_and(|(_, first)| first.named != current.named) {
                return Err("重开压缩子菜单后规范动作匹配发生变化".into());
            }
            last = Some((path, current));
        }
        last.ok_or_else(|| "未重开压缩子菜单".into())
    })?;
    Ok(Preflight {
        pick: selection.resolve(shell, FIRST + selected.offset)?,
        selected,
        path: path.to_vec(),
    })
}
