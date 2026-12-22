//! Read-only provider and projection checks; the opt-in client control is separate.
//! Exact HKCR shell subkeys on this installation (not display captions).
use super::*;
mod popup;
use windows::Win32::System::{Com::CoTaskMemFree, Registry::*};

const VERBS: [(&str, &str); 3] = [
    ("everything", "搜索 everything..."),
    ("git_gui", "git_gui"),
    ("git_shell", "git_shell"),
];

fn registered(class: &str, verb: &str) -> AppResult<&'static str> {
    let key = format!(r"{class}\shell\{verb}");
    let exists = |path: &str, name: &str| -> AppResult<bool> {
        let status = unsafe {
            RegGetValueW(
                HKEY_CLASSES_ROOT,
                &HSTRING::from(path),
                &HSTRING::from(name),
                RRF_RT_ANY | RRF_NOEXPAND,
                None,
                None,
                Some(&mut 0),
            )
        };
        match status {
            ERROR_SUCCESS => Ok(true),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
            _ => Err("无法查询静态动词".into()),
        }
    };
    Ok(if !exists(&format!(r"{key}\command"), "")? {
        "absent"
    } else if exists(&key, "LegacyDisable")? {
        "legacy_disabled"
    } else if exists(&key, "ProgrammaticAccessOnly")? {
        "programmatic"
    } else if exists(&key, "Extended")? {
        "extended"
    } else {
        "registered"
    })
}

// The selection data object is a sibling binding, not evidence that a
// third-party process consumed it. For background use the very same folder
// interface for identity and CreateViewObject; never request desktop verbs.
fn bind(req: &Request<'_>) -> AppResult<Native> {
    let check = |id: *mut Common::ITEMIDLIST, target: &Bound| -> AppResult<()> {
        let expected = shell::Pidl::new(&target.source);
        let same = !id.is_null()
            && expected
                .as_ref()
                .is_ok_and(|p| unsafe { ILIsEqual(p.ptr(), id) }.as_bool());
        unsafe { CoTaskMemFree(Some(id.cast())) };
        if !same {
            return Err("Shell 目标与样本不符".into());
        }
        target.validate().map_err(String::from)
    };
    let context = if let [item] = req.items {
        let names = std::slice::from_ref(&item.source);
        let data = shell::data_object(names, req.owner)?;
        let array: IShellItemArray =
            unsafe { SHCreateShellItemArrayFromDataObject(&data) }.map_err(error)?;
        assert_eq!(unsafe { array.GetCount() }.map_err(error)?, 1);
        let selected = unsafe { array.GetItemAt(0) }.map_err(error)?;
        check(
            unsafe { SHGetIDListFromObject(&selected) }.map_err(error)?,
            item,
        )?;
        shell::context(names, None, req.owner)?
    } else {
        assert!(req.items.is_empty());
        let folder = shell::folder(&req.dir.source)?;
        check(
            unsafe { SHGetIDListFromObject(&folder) }.map_err(error)?,
            req.dir,
        )?;
        unsafe { folder.CreateViewObject(req.owner) }.map_err(error)?
    };
    Native::query(req, context)
}

fn sample(req: &Request<'_>, organized: bool, disabled: [bool; 3]) -> AppResult<()> {
    let native = bind(req).map_err(|_| "bind_target")?;
    let rows = entries(&native).map_err(|_| "provider_rows")?;
    let leaf = |e: &&Entry| e.child.is_invalid() && e.offset.is_some();
    let anonymous = rows.iter().filter(leaf).filter(|e| e.raw.is_none()).count();
    println!("pidl_match=true anonymous_leaves={anonymous} invoked=0");
    let session = Session::new(false, false);
    let moved = popup::configure(&session, req, &rows, organized)?;
    for ((tag, verb), disabled) in VERBS.into_iter().zip(disabled) {
        let mut matches = rows
            .iter()
            .enumerate()
            .filter(|(_, e)| e.raw.as_deref() == Some(verb));
        let Some((pos, row)) = matches.next() else {
            println!("class={tag} provider_canonical=absent");
            if tag == "everything"
                && !matches!(
                    visibility::scope(req.items),
                    crate::settings::MenuScope::File
                )
            {
                return Err("everything_missing".into());
            }
            continue;
        };
        println!(
            "class={tag} provider_canonical=present enabled={}",
            row.enabled
        );
        if disabled {
            return Err("disabled_verb_visible".into());
        }
        let offset = row.offset.ok_or("missing_offset")?;
        if matches.next().is_some()
            || !row.child.is_invalid()
            || !row.enabled
            || rows.iter().filter(|e| e.offset == Some(offset)).count() != 1
        {
            return Err("ambiguous_or_unavailable".into());
        }
        let policy = files::Policy::shell(Arrangement::default());
        let pick = session.in_menu(|| popup::select(req, &native, &policy, pos, row, moved))?;
        let original::Pick::Shell(selected) = pick else {
            return Err("not_shell".into());
        };
        selected.verify(&native).map_err(|_| "selection_identity")?;
        if selected.offset != offset || selected.verb.as_deref() != Some(verb) {
            return Err("verb_or_offset_changed".into());
        }
        files::guard(&native, offset, &policy).map_err(|_| "file_guard")?;
        let cmd = req.popup_verb(&native, req.owner, selected.offset);
        assert!(std::ptr::eq(cmd.context, &native.context) && cmd.offset == offset);
        assert!(matches!(cmd.origin, Origin::Popup { dir, items, .. }
            if std::ptr::eq(dir, req.dir) && std::ptr::eq(items, req.items)));
        popup::validate(req)?;
        println!(
            "class={tag} popup={} selection_verified=true origin_verified=true",
            !req.keys.shift
        );
    }
    popup::validate(req)
}
#[test]
#[ignore = "installed static verbs; private desktop; selection only"]
fn private_search_git() -> AppResult<()> {
    private("search-git", |base, out| {
        let _repo = FixtureRepo::create(out)?;
        let file = create::in_directory(create::Kind::Text("txt"), base.dir)?;
        let folder = &base.items[0];
        let mut failures = 0;
        for (kind, dir, items) in [
            ("file", base.dir, std::slice::from_ref(&file)),
            ("folder", base.dir, base.items),
            ("background", folder, &[][..]),
        ] {
            let mut disabled = [false; 3];
            let mut everything = false;
            for ((tag, verb), blocked) in VERBS.into_iter().zip(&mut disabled) {
                let classes: &[&str] = match kind {
                    "file" => &[
                        "*",
                        "AllFileSystemObjects",
                        ".txt",
                        r"SystemFileAssociations\.txt",
                    ],
                    "folder" => &["Directory", "Folder"],
                    _ => &[r"Directory\Background"],
                };
                for class in classes {
                    let status = registered(class, verb)?;
                    *blocked |= status == "legacy_disabled";
                    everything |= tag == "everything" && status == "registered";
                    println!("sample={kind} class={tag} key={class} static={status}");
                }
            }
            if kind != "file" && !everything {
                return Err("everything_registration_missing".into());
            }
            for organized in [false, true] {
                for shift in [false, true] {
                    for mode in Mode::ALL {
                        let req = Request {
                            dir,
                            items,
                            mode,
                            keys: Mods { shift, ctrl: false },
                            ..*base
                        };
                        println!("sample={kind} mode={mode:?} shift={shift} organized={organized}");
                        if let Err(stage) = sample(&req, organized, disabled) {
                            failures += 1;
                            println!("sample_failed=true stage={stage} invoked=0");
                        }
                    }
                }
            }
        }
        assert_eq!(failures, 0, "Shell 目标或动词复核失败");
        Ok(())
    })
}

mod client;
