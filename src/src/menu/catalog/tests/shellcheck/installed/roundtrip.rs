use super::*;
use std::{
    fs::{self, File},
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::Shell::IShellExtInit,
    },
    core::{GUID, Interface},
};

const PROVIDER: GUID = GUID::from_u128(0x23170f69_40c1_278a_1000_000100020000);
const TEXT: &str = "sample.txt";
const ZIP: &str = "sample.zip";

pub(super) mod joint;

#[test]
#[ignore = "aggregate Shell selection only; requires -Preflight"]
fn private_joint_preflight() -> AppResult<()> {
    if std::env::var_os("ICONLAYER_TEST_7ZIP_PREFLIGHT").as_deref() != Some("1".as_ref()) {
        eprintln!("SKIPPED: preflight gate required; invoked=0");
        return Ok(());
    }
    crate::fixture::project_target()?;
    crate::check::menus::process::private_test(|| {
        with_owner("JointPreflight", |owner| {
            let mut empty = [0u8; 22];
            empty[..4].copy_from_slice(b"PK\x05\x06");
            for (name, bytes, action) in [
                (TEXT, b"fixture".as_slice(), Archive::CompressZip),
                (ZIP, &empty[..], Archive::ExtractHere),
            ] {
                let root = crate::fixture::fresh_dir("joint-preflight")?;
                let dir = Bound::directory(&root)?;
                let _root = dir.lock_directory()?;
                let path = root.join(name);
                let _lease = create(&path, bytes)?;
                let item = dir.child(&path)?;
                for mode in Mode::ALL {
                    for organized in [false, true] {
                        let req = Request {
                            owner,
                            layer: false,
                            dir: &dir,
                            mode,
                            at: POINT { x: 60, y: 50 },
                            ..request(&item)
                        };
                        select(&req, organized, action, true, None)?;
                        inventory(&root, &[name])?;
                        println!("joint_preflight=1 invoked=0");
                    }
                }
            }
            Ok(())
        })
    })
    .map_err(|_| "聚合预检失败".into())
}

#[test]
#[ignore = "real 7-Zip Shell commands; requires ICONLAYER_TEST_7ZIP_ROUNDTRIP=1"]
fn private_zip_roundtrip() -> AppResult<()> {
    roundtrip(false)
}

#[test]
#[ignore = "real aggregate Shell; requires explicit -Run -Aggregate"]
fn private_aggregate_zip_roundtrip() -> AppResult<()> {
    if std::env::var_os("ICONLAYER_TEST_7ZIP_AGGREGATE").as_deref() != Some("1".as_ref()) {
        eprintln!("SKIPPED: aggregate gate required; invoked=0");
        return Ok(());
    }
    roundtrip(true)
}

fn roundtrip(aggregate: bool) -> AppResult<()> {
    if std::env::var_os("ICONLAYER_TEST_7ZIP_ROUNDTRIP").as_deref() != Some("1".as_ref()) {
        eprintln!("SKIPPED: ICONLAYER_TEST_7ZIP_ROUNDTRIP=1 required; invoked=0");
        return Ok(());
    }
    crate::fixture::project_target()?;
    crate::check::menus::process::private_test(|| {
        with_owner("ZipRoundtrip", |owner| {
            for mode in Mode::ALL {
                for organized in [false, true] {
                    println!("mode={mode:?} organized={organized}");
                    sample(owner, mode, organized, aggregate)?;
                    println!("zip_verified=1 extracted_verified=1");
                }
            }
            Ok(())
        })
    })
    .map_err(|_| "7-Zip 隔离往返检查失败".into())
}

fn popup(
    req: &Request<'_>,
    shell: &Native,
    policy: &files::Policy,
    organized: bool,
    expected: &Preflight,
    target: Target,
) -> AppResult<original::Pick> {
    // Store captures outside the exact-inventory sample trees. Only this
    // isolated provider sees our generated basenames.
    let png = if matches!(target, Target::Joint(..)) {
        None
    } else {
        Some(crate::fixture::fresh_dir("zip-popup")?.join("select"))
    };
    let png = png.as_deref();
    let path = &expected.path;
    if req.mode == Mode::Native && !organized {
        let check: Option<probe::grouped::RootCheck> = match target {
            Target::Joint(_, branch) => {
                let (root, count) = (shell.popup.0, shell.count);
                Some(Box::new(move |menu, child| {
                    if menu != root || child != branch.child {
                        return Err("原生聚合菜单分支已改变".into());
                    }
                    branch.check_root(menu, count)?;
                    println!("peer_visible_root=1");
                    Ok(())
                }))
            }
            _ => None,
        };
        return probe::grouped::drive_checked(req.owner, path, png, false, false, check, || {
            shell
                .track_original(
                    req,
                    None,
                    &|| req.items[0].validate(),
                    &mut Report::default(),
                )
                .map_err(String::from)
        })?
        .ok_or_else(|| "原始菜单未返回选择".into());
    }
    let mut list = Catalog::session(req, shell, policy)?;
    let (page, parents) = branch(&list, shell, organized, target)?;
    let (&index, route) = path.split_last().ok_or("缺少预检路径")?;
    assert_eq!(route, parents.as_slice());
    let rows = std::mem::take(&mut list.rows);
    let mapped = Cell::new(None);
    let token = {
        let source = RefCell::new(&mut list);
        let load = |key| {
            if key != page {
                return Err("扩展子菜单已改变".into());
            }
            let mut list = source.borrow_mut();
            let children = list.load(key, req, shell, policy)?;
            let ((pos, token), selected) = leaf(&list, &children, shell, policy, target)?;
            if pos != index || selected != expected.selected {
                return Err("弹窗动作与预检不符".into());
            }
            mapped.set(Some(token));
            Ok(children)
        };
        if req.mode == Mode::Native {
            let close = |key| source.borrow_mut().close(key);
            probe::grouped::drive_with_capture(req.owner, path, png, false, false, || {
                mirror::show_session(req.owner, req.at, &rows, &load, &close)
            })?
        } else {
            presenter::management::grouped_with_capture(req, &rows, path, png, &load)?
        }
    }
    .ok_or("未选中扩展命令")?;
    assert_eq!(mapped.get(), Some(token));
    list.finish(shell, token)
}

type Dispatch = fn(&Request<'_>, Native, original::Pick, bool) -> AppResult<()>;

fn select(
    req: &Request<'_>,
    organized: bool,
    action: Archive,
    aggregate: bool,
    dispatch: Option<Dispatch>,
) -> AppResult<()> {
    println!("stage={action:?}");
    let [item] = req.items else {
        return Err("仅允许单个专用样本".into());
    };
    item.validate()?;
    let data = shell::data_object(std::slice::from_ref(&item.source), req.owner)?;
    let init: IShellExtInit =
        unsafe { CoCreateInstance(&PROVIDER, None, CLSCTX_INPROC_SERVER) }.map_err(error)?;
    unsafe { init.Initialize(None, &data, None) }.map_err(error)?;
    let reference = Native::query(req, init.cast().map_err(error)?)?;
    let (shell, proof) = if aggregate {
        println!("joint_stage=reference");
        let proof = joint::Proof::new(&reference, action)?;
        println!("joint_stage=query");
        let shell = Native::query_original(req, false, None, &mut Report::default(), &|| {
            item.validate()
        })?;
        (shell, Some(proof))
    } else {
        (reference, None)
    };
    let target = if let Some(proof) = &proof {
        println!("joint_stage=branch");
        Target::Joint(action, proof.verify(&shell, None)?)
    } else {
        Target::Exact(action)
    };
    let scope = visibility::scope(req.items);
    let session = Session::new(false, false);
    let mut prefs = session.current();
    prefs.menu_organization = organized;
    if organized {
        let rows = entries(&shell)?;
        let mut pages = rows.iter().enumerate().filter(|(_, r)| match target {
            Target::Joint(_, branch) => r.child == branch.child && r.enabled,
            _ => r.enabled && !r.child.is_invalid(),
        });
        let (index, _) = pages.next().ok_or("缺少扩展子菜单")?;
        assert!(pages.next().is_none());
        let top = visibility::identify(scope, &visibility::Path::root(req.items), &rows);
        let key = &top[index].as_ref().ok_or("缺少子菜单身份")?.key;
        let roots = std::slice::from_ref(key);
        let folder = prefs.create_folder(scope, roots, None, GROUP)?;
        prefs.move_node(scope, roots, key, Some(&folder), None)?;
    }
    session.commit(prefs)?;
    let policy = files::Policy::shell(Arrangement::default());
    let verify_pick = |pick: &original::Pick, selected: Selected| -> AppResult<()> {
        let original::Pick::Shell(command) = pick else {
            return Err("非 Shell 命令".into());
        };
        assert_eq!(selected.named, action);
        assert_eq!(command.offset, selected.offset);
        assert_eq!(archive(command.verb.as_deref()), Some(action));
        let mut matching = (0..shell.count).filter(|&offset| {
            archive(canonical(&shell.context, offset).as_deref()) == Some(action)
        });
        assert!(matching.next() == Some(command.offset) && matching.next().is_none());
        if let (Some(proof), Target::Joint(_, branch)) = (&proof, target)
            && proof.verify(&shell, Some(command.offset))? != branch
        {
            return Err("聚合分支已替换".into());
        }
        command.verify(&shell)?;
        files::guard(&shell, command.offset, &policy)?;
        item.validate().map_err(String::from)
    };
    let pick = session.in_menu(|| -> AppResult<_> {
        if aggregate {
            println!("joint_stage=selection");
        }
        assert_eq!(settings::organized(scope), organized);
        let expected = if req.mode == Mode::Native && !organized {
            direct(&shell, target)?
        } else {
            projected(&shell, req, &policy, organized, target)?
        };
        verify_pick(&expected.pick, expected.selected)?;
        if dispatch.is_none() {
            if let Target::Joint(_, branch) = target {
                branch.report();
            }
            return Ok(expected.pick);
        }
        if aggregate {
            println!("joint_stage=popup");
        }
        let pick = popup(req, &shell, &policy, organized, &expected, target)?;
        verify_pick(&pick, expected.selected)?;
        if let Target::Joint(_, branch) = target {
            branch.report();
            let loaded = unsafe { GetModuleHandleW(w!("shell.dll")) }.is_ok();
            println!("shell_dll_loaded={loaded}");
            println!("aggregate_branch_verified=1 peer_present=1");
        }
        println!("popup_selection_verified=1");
        Ok(pick)
    })?;
    if let Some(run) = dispatch {
        run(req, shell, pick, aggregate)?;
    }
    Ok(())
}

fn invoke(
    req: &Request<'_>,
    shell: Native,
    pick: original::Pick,
    aggregate: bool,
) -> AppResult<()> {
    let item = &req.items[0];
    let mut report = Report::default();
    if aggregate {
        println!("joint_stage=dispatch");
    }
    req.finish_session(
        shell,
        Some(pick),
        crate::menu::original::CommandHost {
            dialog_owner: req.owner,
            operations: &Operations::new(req.owner, false)?,
            arrangement: &Arrangement::default(),
        },
        &|| item.validate(),
        |_, _| Err("禁止回退到应用命令".into()),
        &mut report,
    )?;
    assert_eq!(report.count, 1);
    assert_eq!(report.dispatch_owner, "shell");
    assert!(!report.cancelled);
    println!("shell_dispatch=1");
    Ok(())
}

fn check_io(e: io::Error) -> String {
    format!("样本 I/O 失败: {:?}", e.kind())
}

// Hold read-only leases through both invocations. Poll only for completion
// of the async writer, never retry an invocation or reopen a finished file.
fn completed(path: &Path) -> AppResult<(File, Vec<u8>)> {
    let start = Instant::now();
    let mut file = loop {
        match File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
        {
            Ok(file) => break file,
            Err(e)
                if matches!(e.raw_os_error(), Some(2 | 32))
                    && start.elapsed() < Duration::from_secs(3) =>
            {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(check_io(e)),
        }
    };
    let meta = file.metadata().map_err(check_io)?;
    assert!(meta.is_file() && (1..=4096).contains(&meta.len()));
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(check_io)?;
    Ok((file, bytes))
}

fn create(path: &Path, bytes: &[u8]) -> AppResult<File> {
    File::create_new(path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(check_io)?;
    let (lock, actual) = completed(path)?;
    assert!(actual == bytes);
    Ok(lock)
}

fn inventory(dir: &Path, expected: &[&str]) -> AppResult<()> {
    let mut count = 0;
    for entry in fs::read_dir(dir).map_err(check_io)? {
        let name = entry.map_err(check_io)?.file_name();
        assert!(expected.iter().any(|&s| name == s));
        count += 1;
    }
    assert_eq!(count, expected.len());
    Ok(())
}

// Only accept a small, single-member ZIP with the fixture basename in
// both headers, no spanning, ZIP64, encryption or archive comment.
fn check_zip(bytes: &[u8], size: usize) {
    let word = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]) as usize;
    let number = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
    assert!(bytes.len() >= 30 + 46 + 22);
    let end = bytes.len() - 22;
    assert!(bytes[end..].starts_with(b"PK\x05\x06"));
    assert!(
        number(end + 4) == 0 && word(end + 8) == 1 && word(end + 10) == 1 && word(end + 20) == 0
    );
    let central = number(end + 16);
    assert!(central <= end - 46 && number(end + 12) == end - central);
    assert!(bytes[central..].starts_with(b"PK\x01\x02") && number(central + 42) == 0);
    assert!(bytes.starts_with(b"PK\x03\x04") && word(6) & 1 == 0 && word(central + 8) == word(6));
    assert!(number(22) == size && number(central + 24) == size);
    assert!(word(26) == TEXT.len() && bytes[30..].starts_with(TEXT.as_bytes()));
    assert!(word(central + 28) == TEXT.len() && bytes[central + 46..].starts_with(TEXT.as_bytes()));
    assert!(central + 46 + TEXT.len() + word(central + 30) + word(central + 32) == end);
}

fn sample(owner: HWND, mode: Mode, organized: bool, aggregate: bool) -> AppResult<()> {
    let root = crate::fixture::fresh_dir("zip-roundtrip")?;
    let dir = Bound::directory(&root)?;
    let _root = dir.lock_directory()?;
    let text = root.join(TEXT);
    let payload = format!("fixture {mode:?} {organized} {}", std::process::id());
    let _text = create(&text, payload.as_bytes())?;
    let run = |dir: &Bound, item: &Bound, action| {
        let req = Request {
            owner,
            layer: false,
            dir,
            mode,
            at: POINT { x: 60, y: 50 },
            ..request(item)
        };
        select(&req, organized, action, aggregate, Some(invoke))
    };
    let source = dir.child(&text)?;
    inventory(&root, &[TEXT])?;
    run(&dir, &source, Archive::CompressZip)?;
    let (_zip, bytes) = completed(&root.join(ZIP))?;
    source.validate()?;
    inventory(&root, &[TEXT, ZIP])?;
    check_zip(&bytes, payload.len());

    let out = root.join("output");
    fs::create_dir(&out).map_err(check_io)?;
    let destination = Bound::directory(&out)?;
    let _out = destination.lock_directory()?;
    inventory(&out, &[])?;
    let copy = out.join(ZIP);
    let _copy = create(&copy, &bytes)?;
    let input = destination.child(&copy)?;
    inventory(&out, &[ZIP])?;
    run(&destination, &input, Archive::ExtractHere)?;
    let (_result, actual) = completed(&out.join(TEXT))?;
    assert!(actual == payload.as_bytes());
    source.validate()?;
    input.validate()?;
    inventory(&out, &[ZIP, TEXT])?;
    inventory(&root, &[TEXT, ZIP, "output"])
}
