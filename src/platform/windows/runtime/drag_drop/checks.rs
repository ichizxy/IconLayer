//! Explicit diagnostic: all real copy/move operations stay inside test/output.
use super::*;
mod folders;
use std::{
    fs,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Fixture {
    root: PathBuf,
    base: PathBuf,
}
impl Fixture {
    fn create() -> AppResult<Self> {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        fs::create_dir_all(&base)?;
        let root = base.join(format!(
            "ole-transfer-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&root)?;
        Ok(Self { root, base })
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // Resolve both paths immediately before recursive cleanup; never clean a
        // user-selected directory or a symlink outside this diagnostic's root.
        if let (Ok(base), Ok(root)) = (self.base.canonicalize(), self.root.canonicalize()) {
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("ole-transfer-"))
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
pub(in crate::platform::windows) fn probe_transfers() -> AppResult<serde_json::Value> {
    let _ole = ole::Apartment::new()?;
    let fixture = Fixture::create()?;
    let destination = fixture.root.join("destination");
    fs::create_dir(&destination)?;
    let mut operations = Vec::new();
    for (name, key, requested, moved) in [
        ("复制测试.txt", MK_CONTROL, DROPEFFECT_COPY, false),
        ("移动测试.txt", MK_SHIFT, DROPEFFECT_MOVE, true),
        (
            "默认移动测试.txt",
            MODIFIERKEYS_FLAGS(0),
            DROPEFFECT_MOVE,
            true,
        ),
    ] {
        let source = fixture.root.join(name);
        let output = destination.join(name);
        let contents = b"project-owned OLE transfer fixture";
        fs::write(&source, contents)?;
        let (data, offered) = if key.0 == 0 {
            ole::source_data(&[source.clone().into()])?
        } else {
            (
                ole::file_data(std::slice::from_ref(&source))?,
                DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
            )
        };
        let target = directory_target(&destination)?;
        let point = POINTL::default();
        let mut effect = offered;
        unsafe {
            target.DragEnter(&data, MK_LBUTTON | key, point, &mut effect)?;
            if effect & requested != requested {
                let _ = target.DragLeave();
                return Err(format!("系统目录目标未接受 {name}：{effect:?}").into());
            }
            effect = requested;
            target.Drop(&data, key, point, &mut effect)?;
        }
        // Some Shell targets finish asynchronously. Pump only this diagnostic's
        // message queue while waiting; no synthetic mouse or keyboard input.
        let until = Instant::now() + Duration::from_secs(5);
        while (!output.exists() || (moved && source.exists())) && Instant::now() < until {
            unsafe {
                let mut message: MSG = zeroed();
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if fs::read(&output)? != contents || source.exists() == moved {
            return Err(format!("{name} 的目标内容或源路径状态错误").into());
        }
        operations.push(serde_json::json!({"operation": if moved { "move" } else { "copy" }, "default_without_modifiers":key.0==0,"offered_effects":offered.0,"returned_effect": effect.0,"content_verified":true,"source_exists":source.exists()}));
    }
    Ok(
        serde_json::json!({"native_directory_transfers":"passed","operations":operations,"folders_and_shortcuts":folders::run(&fixture, &destination)?,"mixed_links":probe_links(&fixture)?,"scope":"project test/output fixtures only","mouse_drag_gesture":"not tested"}),
    )
}

fn probe_links(fixture: &Fixture) -> AppResult<serde_json::Value> {
    let destination = fixture.root.join("links");
    fs::create_dir(&destination)?;
    let source = fixture.root.join("链接样例.txt");
    let contents = b"original stays in the fixture";
    fs::write(&source, contents)?;
    let items = vec![
        ItemTarget::FileSystem(source.clone()),
        ItemTarget::Shell("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into()),
    ];
    let data = ole::item_data(&items)?;
    let target = directory_target(&destination)?;
    let point = POINTL::default();
    let mut effect = DROPEFFECT_LINK;
    unsafe {
        target.DragEnter(
            &data,
            MK_LBUTTON | MK_CONTROL | MK_SHIFT,
            point,
            &mut effect,
        )?;
        if effect != DROPEFFECT_LINK {
            let _ = target.DragLeave();
            return Err(format!("Shell 目录没有接受混合链接：{effect:?}").into());
        }
        target.Drop(&data, MK_CONTROL | MK_SHIFT, point, &mut effect)?;
    }
    let until = Instant::now() + Duration::from_secs(5);
    let links = loop {
        let links = fs::read_dir(&destination)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()?;
        if links.len() == items.len() {
            break links;
        }
        if Instant::now() > until {
            return Err("混合拖出没有生成完整链接".into());
        }
        unsafe {
            let mut message: MSG = zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut resolved = BTreeSet::new();
    for path in &links {
        if path
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("lnk"))
        {
            return Err("生成了非链接文件".into());
        }
        resolved.insert(link_target(path)?);
    }
    if resolved != items.into_iter().collect() || fs::read(&source)? != contents {
        return Err("链接指向错误或原文件发生改变".into());
    }
    Ok(
        serde_json::json!({"status":"passed","created_shortcuts":links.len(),"targets_verified":true,"source_unchanged":true,"returned_effect":effect.0}),
    )
}

fn link_target(path: &std::path::Path) -> AppResult<ItemTarget> {
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ,
            },
            UI::Shell::{
                IShellLinkW, SHCreateItemFromIDList, SIGDN_DESKTOPABSOLUTEPARSING, ShellLink,
            },
        },
        core::{Interface, PWSTR},
    };
    struct Memory(*mut std::ffi::c_void);
    impl Drop for Memory {
        fn drop(&mut self) {
            unsafe {
                CoTaskMemFree(Some(self.0));
            }
        }
    }
    let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?
            .Load(PCWSTR(name.as_ptr()), STGM_READ)?;
        let pidl = Memory(link.GetIDList()?.cast());
        if pidl.0.is_null() {
            return Err("快捷方式缺少目标".into());
        }
        let item: IShellItem = SHCreateItemFromIDList(pidl.0.cast())?;
        let name = Memory(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?.0.cast());
        let value = PWSTR(name.0.cast()).to_string()?;
        Ok(if value.starts_with("::{") {
            ItemTarget::Shell(value)
        } else {
            ItemTarget::FileSystem(PathBuf::from(value))
        })
    }
}
