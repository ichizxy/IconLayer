//! Two watched names, each with a second NTFS link outside both roots.
//! Observe actual automatic repaints; do not send F5 or issue an image request.
use super::*;
use crate::snapshot::{Stamp, stamp};
use windows::core::HSTRING;

struct Link {
    label: &'static str,
    name: PathBuf,
    alias: PathBuf,
    identity: (u64, [u8; 16]),
}

impl Link {
    fn link(&self) -> AppResult<()> {
        if fs::hard_link(&self.name, &self.alias).is_err() {
            println!(
                r#"{{"sync":"outside-link","status":"blocked","expected":"same-volume hard link","actual":"unavailable","reason":"cannot_create_fixture_link","evidence":""}}"#
            );
            return Err("fixture hard link unavailable".into());
        }
        self.validate()
    }
    fn validate(&self) -> AppResult<()> {
        verify!(file_id(&self.name)? == self.identity && file_id(&self.alias)? == self.identity);
        Ok(())
    }
    fn rewrite(&self) -> AppResult<()> {
        self.validate()?;
        let file = File::options().write(true).open(&self.alias).map_err(io)?;
        file.set_len(0).map_err(io)?;
        Image {
            w: 320,
            h: 256,
            data: vec![BLUE; 320 * 256],
        }
        .write(file)
    }
    fn hide(&self, hidden: bool) -> AppResult<()> {
        self.validate()?;
        let mut attr = fs::metadata(&self.alias).map_err(io)?.file_attributes();
        if hidden {
            attr |= FILE_ATTRIBUTE_HIDDEN.0;
        } else {
            attr &= !FILE_ATTRIBUTE_HIDDEN.0;
        }
        unsafe {
            SetFileAttributesW(
                &HSTRING::from(self.alias.as_os_str()),
                FILE_FLAGS_AND_ATTRIBUTES(attr),
            )
        }
        .map_err(|_| "fixture attribute change")
        .map(|_| ())
        .map_err(String::from)
    }
}

fn observe(p: &Probe, link: &Link, version: Stamp) -> (bool, bool, bool, u32) {
    let mut state = p.window.state.borrow_mut();
    let Some(id) = state.items().iter().position(|i| i.source == link.name) else {
        return (false, false, false, 0);
    };
    let f = state.desktop.icon_frame(id);
    let at = center(f.icon);
    let bound = state.bind(id).version == Some(version);
    let loaded = state.images.kind(id, f.icon.right - f.icon.left) == Some(Kind::Thumbnail)
        && state.desktop.hit(at) == Some(id);
    let w = state.canvas.dib.w;
    let rgb = state.canvas.dib.pixels()[(at.y * w + at.x) as usize] & 0xffffff;
    (true, bound, loaded, rgb)
}

fn phase(p: &Probe, links: &[Link; 2], case: &str, wanted: Option<u32>) -> AppResult<bool> {
    let start = Instant::now();
    let versions = links
        .iter()
        .map(|link| stamp(link.alias.as_os_str()).ok_or("missing fixture stamp"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut valid = true;
    let matches = |(visible, version, loaded, rgb)| match wanted {
        Some(color) => visible && version && loaded && near(rgb, color),
        None => !visible,
    };
    p.pump_until(|| {
        links
            .iter()
            .enumerate()
            .all(|(i, link)| matches(observe(p, link, versions[i])))
            || start.elapsed() > Duration::from_millis(3250)
    })?;
    let ms = start.elapsed().as_millis();
    let file = format!("outside-{case}.png");
    let evidence = format!(
        "target/{}/{}",
        p.dir.file_name().unwrap().to_string_lossy(),
        file
    );
    p.window
        .state
        .borrow_mut()
        .canvas
        .dib
        .image()
        .write(File::create_new(p.dir.join(&file)).map_err(io)?)?;
    for (i, link) in links.iter().enumerate() {
        let actual = observe(p, link, versions[i]);
        let (visible, bound, loaded, rgb) = actual;
        let path = link.name.as_os_str();
        let direct = fs::metadata(&link.alias).map_err(io)?;
        let dirent = fs::read_dir(link.name.parent().unwrap())
            .map_err(io)?
            .filter_map(Result::ok)
            .find(|e| e.path() == link.name)
            .ok_or("fixture name missing")?
            .metadata()
            .map_err(io)?;
        let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
        unsafe {
            GetFileAttributesExW(
                &HSTRING::from(path),
                GetFileExInfoStandard,
                (&raw mut data).cast(),
            )
        }
        .map_err(|_| "fixture attributes unavailable")?;
        let hidden = direct.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0;
        let handle = stamp(path) == Some(versions[i]);
        let ok = matches(actual) && handle && hidden == wanted.is_none() && ms < 3250;
        let (status, reason) = if ok {
            ("pass", "")
        } else {
            ("fail", "stale_binding_visibility_or_pixels")
        };
        println!(
            r#"{{"sync":"outside-{case}-{}","status":"{status}","expected":{{"visible":{},"rgb":"{:06x}","automatic":true}},"actual":{{"visible":{visible},"bound_current":{bound},"thumbnail_hit":{loaded},"rgb":"{rgb:06x}","handle_current":{handle},"directory_bytes":{},"alias_bytes":{},"by_path_bytes":{},"directory_hidden":{},"alias_hidden":{hidden},"by_path_hidden":{},"ms":{ms}}},"reason":"{reason}","evidence":"{evidence}"}}"#,
            link.label,
            wanted.is_some(),
            wanted.unwrap_or(0),
            dirent.file_size(),
            direct.file_size(),
            data.nFileSizeLow,
            dirent.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0,
            data.dwFileAttributes & FILE_ATTRIBUTE_HIDDEN.0 != 0
        );
        valid &= ok;
    }
    Ok(valid)
}

pub(super) fn run() -> AppResult<()> {
    let dir = fixture::fresh_dir("sync")?;
    let _root = Bound::directory(&dir)?.lock_directory()?;
    let primary = dir.join("primary");
    let public = dir.join("public");
    let peer = dir.join("outside");
    let mut locks = Vec::new();
    for path in [&primary, &public, &peer] {
        fs::create_dir(path).map_err(io)?;
        locks.push(Bound::directory(path)?.lock_directory()?);
    }
    let create = |label| -> AppResult<Link> {
        let name = primary.join(format!("A-{label}.png"));
        picture(&name, RED)?;
        Ok(Link {
            label,
            identity: file_id(&name)?,
            name,
            alias: peer.join(format!("B-{label}.png")),
        })
    };
    let links = [create("before")?, create("after")?];
    links[0].link()?;
    let p = Probe {
        window: Window::isolated_roots(&primary, &public, Vec::new())?,
        dir: &dir,
    };
    p.show()?;
    p.pump_until(|| {
        links.iter().all(|l| {
            let Some(v) = stamp(l.name.as_os_str()) else {
                return false;
            };
            let (_, bound, loaded, rgb) = observe(&p, l, v);
            bound && loaded && near(rgb, RED)
        })
    })?;
    links[1].link()?;
    let mut ok = phase(&p, &links, "initial", Some(RED))?;
    for link in &links {
        link.rewrite()?;
    }
    ok &= phase(&p, &links, "rewrite", Some(BLUE))?;
    for link in &links {
        link.hide(true)?;
    }
    ok &= phase(&p, &links, "hidden", None)?;
    for link in &links {
        link.hide(false)?;
    }
    ok &= phase(&p, &links, "visible", Some(BLUE))?;
    for link in &links {
        link.validate()?;
    }
    if ok {
        Ok(())
    } else {
        Err("sync: outside hard link stale".into())
    }
}
