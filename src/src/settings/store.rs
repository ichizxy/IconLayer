//! One bounded settings file, separate from preview layouts. Opening a
//! desktop does not create anything; a save replaces only the version read.
use super::*;
use crate::snapshot::Bound;
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
};

const NAME: &str = "settings.txt";
const LIMIT: u64 = 256 * 1024;
const INVALID: &str = "桌面设置格式无效或版本不兼容，未覆盖原文件";
const IO: &str = "无法读写桌面设置，未应用更改";
const CHANGED: &str = "桌面设置已在其他窗口更改，请重新启动后再试";

pub(super) fn personal() -> bool {
    !cfg!(test) && !crate::check::isolated() && std::env::var_os("ICON_LAYER_TEST_ROOT").is_none()
}

pub(super) struct Store {
    root: PathBuf,
    current: Option<Preferences>,
}

fn pin(path: &Path) -> AppResult<File> {
    Bound::directory(path)
        .and_then(|dir| dir.lock_directory())
        .map_err(|_| IO.into())
}

fn read(path: &Path) -> AppResult<Option<Preferences>> {
    let file = match File::options()
        .read(true)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).0)
        .open(path)
    {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(IO.into()),
        Ok(file) => file,
    };
    let metadata = file.metadata().map_err(|_| IO)?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || metadata.len() > LIMIT
    {
        return Err(INVALID.into());
    }
    let mut text = String::new();
    file.take(LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|_| IO)?;
    if text.len() as u64 != metadata.len() {
        return Err(CHANGED.into());
    }
    decode(&text).map(Some)
}

impl Store {
    pub(super) fn daily() -> AppResult<Self> {
        Self::open(crate::fixture::local_data().map_err(|_| IO)?)
    }

    pub(super) fn open(root: PathBuf) -> AppResult<Self> {
        let _root = pin(&root)?;
        let dir = root.join("IconLayer");
        let current = match dir.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(_) => return Err(IO.into()),
            Ok(_) => {
                let _dir = pin(&dir)?;
                read(&dir.join(NAME))?
            }
        };
        Ok(Self { root, current })
    }

    pub(super) fn record(&self) -> Option<&Preferences> {
        self.current.as_ref()
    }

    pub(super) fn save(&mut self, next: &Preferences) -> AppResult<()> {
        if self.record() == Some(next) {
            return Ok(());
        }
        let bytes = encode(next)?;
        let _root = pin(&self.root)?;
        let dir = self.root.join("IconLayer");
        if let Err(e) = fs::create_dir(&dir)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(IO.into());
        }
        let _dir = pin(&dir)?;
        let path = dir.join(NAME);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let stage = dir.join(format!("settings-{}-{now}.tmp", std::process::id()));
        let mut temp = File::create_new(&stage).map_err(|_| IO)?;
        let result = (|| {
            temp.write_all(bytes.as_bytes())
                .and_then(|_| temp.sync_all())
                .map_err(|_| IO)?;
            drop(temp);
            if read(&path)? != self.current {
                return Err(CHANGED.into());
            }
            fs::rename(&stage, &path).map_err(|_| IO.to_string())
        })();
        if result.is_err() {
            let _ = fs::remove_file(stage);
        }
        result?;
        self.current = Some(next.clone());
        Ok(())
    }
}

// Persist only opaque semantic identifiers. Never accept labels, verbs,
// paths or unconstrained provider data as settings keys.
fn valid(key: &str) -> bool {
    key.len() == 17 && key.starts_with('k') && key[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn scope_id(scope: MenuScope) -> &'static str {
    match scope {
        MenuScope::Desktop => "desktop",
        MenuScope::File => "file",
        MenuScope::Folder => "folder",
        MenuScope::Multiple => "multiple",
        MenuScope::RecycleBin => "recycle",
        MenuScope::Other => "other",
    }
}

fn parse_scope(id: &str) -> AppResult<MenuScope> {
    MenuScope::ALL
        .into_iter()
        .find(|&s| scope_id(s) == id)
        .ok_or_else(|| INVALID.into())
}

// Optional v1 extension after the original hide lines. Each menu or folder
// owns a list ending in "end"; the only free text is a folder's chosen name.
fn write_nodes(text: &mut String, nodes: &[MenuNode]) {
    for node in nodes {
        match node {
            MenuNode::Item(key) => text.push_str(&format!("{key}\n")),
            MenuNode::Child { key, parents } => {
                text.push_str(&format!("child {} {key}\n", parents.join(" ")));
            }
            MenuNode::Folder {
                key,
                name,
                children,
            } => {
                text.push_str(&format!("{key} {name}\n"));
                write_nodes(text, children);
            }
        }
    }
    text.push_str("end\n");
}

fn read_nodes<'a>(
    lines: &mut impl Iterator<Item = &'a str>,
    depth: usize,
) -> AppResult<Vec<MenuNode>> {
    if depth > organization::MAX_DEPTH {
        return Err(INVALID.into());
    }
    let mut nodes = vec![];
    loop {
        let line = lines.next().ok_or(INVALID)?;
        if line == "end" {
            return Ok(nodes);
        }
        nodes.push(
            if let Some((key, name)) = line.split_once(' ')
                && organization::folder_key(key)
            {
                MenuNode::Folder {
                    key: key.into(),
                    name: name.into(),
                    children: read_nodes(lines, depth + 1)?,
                }
            } else if let Some(route) = line.strip_prefix("child ") {
                let (parents, key) = route.rsplit_once(' ').ok_or(INVALID)?;
                MenuNode::Child {
                    key: key.into(),
                    parents: parents.split(' ').map(String::from).collect(),
                }
            } else if valid(line) {
                MenuNode::Item(line.into())
            } else {
                return Err(INVALID.into());
            },
        );
    }
}

// Check the same invariants both ways, including keys for commands not
// encountered in this session. A hidden folder must exist in that scope.
fn validate(prefs: &Preferences) -> AppResult<()> {
    prefs.label_font.validate().map_err(|_| INVALID)?;
    fn check<'a>(
        nodes: &'a [MenuNode],
        depth: usize,
        keys: &mut BTreeSet<&'a str>,
        folders: &mut usize,
    ) -> AppResult<()> {
        if depth > organization::MAX_DEPTH {
            return Err(INVALID.into());
        }
        for node in nodes {
            if !keys.insert(node.key()) {
                return Err(INVALID.into());
            }
            match node {
                MenuNode::Item(key) if valid(key) => (),
                MenuNode::Child { key, parents }
                    if depth > 0
                        && valid(key)
                        && (1..12).contains(&parents.len())
                        && parents.iter().all(|k| valid(k))
                        && parents.iter().chain([key]).collect::<BTreeSet<_>>().len()
                            == parents.len() + 1 => {}
                MenuNode::Folder {
                    key,
                    name,
                    children,
                } if organization::folder_key(key) => {
                    *folders += 1;
                    if *folders > organization::MAX_FOLDERS
                        || organization::folder_name(name).ok() != Some(name.as_str())
                    {
                        return Err(INVALID.into());
                    }
                    check(children, depth + 1, keys, folders)?;
                }
                _ => return Err(INVALID.into()),
            }
        }
        Ok(())
    }
    for scope in MenuScope::ALL {
        let mut keys = BTreeSet::new();
        if let Some(nodes) = prefs.organization.0.get(&scope) {
            if nodes.is_empty() {
                return Err(INVALID.into());
            }
            let mut folders = 0;
            check(nodes, 0, &mut keys, &mut folders)?;
        }
        for (s, key) in &prefs.hidden {
            if *s == scope && !valid(key) && !keys.contains(key.as_str()) {
                return Err(INVALID.into());
            }
        }
    }
    Ok(())
}

pub(super) fn encode(prefs: &Preferences) -> AppResult<String> {
    validate(prefs)?;
    let mode = match prefs.mode {
        menu::Mode::Native => "native",
        menu::Mode::Builtin => "day",
        menu::Mode::Custom => "night",
    };
    let size = match prefs.size {
        None => "system",
        Some(IconSize::Small) => "small",
        Some(IconSize::Medium) => "medium",
        Some(IconSize::Large) => "large",
    };
    let mut text = format!(
        "IconLayer 1\nmode {mode}\nsize {size}\nbadges {}\ncheckboxes {}\n",
        prefs.badges, prefs.checkboxes
    );
    // Native is the original v1 format, including its storage limit.
    match prefs.label_style {
        LabelStyle::Native => {}
        LabelStyle::Light => text.push_str("labels light\n"),
        LabelStyle::Dark => text.push_str("labels dark\n"),
    }
    match prefs.material {
        MenuMaterial::Default => {}
        MenuMaterial::Cloud => text.push_str("material cloud\n"),
        MenuMaterial::Acrylic => text.push_str("material acrylic\n"),
        MenuMaterial::Glass => text.push_str("material glass\n"),
    }
    // v1 used absence for Island. Keep its encoding and capacity unchanged.
    if prefs.design != Design::Island {
        text.push_str(&format!("design {}\n", prefs.design.id()));
    }
    // Keep the opt-in even when another design temporarily hides its switch.
    if prefs.wallpaper_blur {
        text.push_str("wallpaper-blur\n");
    }
    // Visibility never erases a user's font, size or label style.
    if !prefs.show_labels {
        text.push_str("labels-hidden\n");
    }
    if let Some(family) = &prefs.label_font.family {
        text.push_str(&format!("font {family}\n"));
    }
    if let Some(points) = prefs.label_font.points {
        text.push_str(&format!("points {points}\n"));
    }
    for (scope, key) in &prefs.hidden {
        text.push_str(&format!("hide {} {key}\n", scope_id(*scope)));
    }
    for (scope, nodes) in &prefs.organization.0 {
        text.push_str(&format!("menu {}\n", scope_id(*scope)));
        write_nodes(&mut text, nodes);
    }
    if text.len() as u64 > LIMIT {
        return Err("设置超过容量上限，未应用更改".into());
    }
    Ok(text)
}

pub(super) fn decode(text: &str) -> AppResult<Preferences> {
    if text.len() as u64 > LIMIT {
        return Err(INVALID.into());
    }
    let mut lines = text.lines();
    if lines.next() != Some("IconLayer 1") {
        return Err(INVALID.into());
    }
    let mode = match lines.next() {
        Some("mode native") => menu::Mode::Native,
        Some("mode day") => menu::Mode::Builtin,
        Some("mode night") => menu::Mode::Custom,
        _ => return Err(INVALID.into()),
    };
    let size = match lines.next() {
        Some("size system") => None,
        Some("size small") => Some(IconSize::Small),
        Some("size medium") => Some(IconSize::Medium),
        Some("size large") => Some(IconSize::Large),
        _ => return Err(INVALID.into()),
    };
    let mut flag = |prefix| {
        lines
            .next()
            .and_then(|s| s.strip_prefix(prefix)?.parse().ok())
            .ok_or(INVALID)
    };
    let badges = flag("badges ")?;
    let checkboxes = flag("checkboxes ")?;
    let mut lines = lines.peekable();
    let label_style = match lines.next_if(|s| s.starts_with("labels ")) {
        None => LabelStyle::Native,
        Some("labels light") => LabelStyle::Light,
        Some("labels dark") => LabelStyle::Dark,
        _ => return Err(INVALID.into()),
    };
    let material = match lines.next_if(|s| s.starts_with("material ")) {
        None => MenuMaterial::Default,
        Some("material cloud") => MenuMaterial::Cloud,
        Some("material acrylic") => MenuMaterial::Acrylic,
        Some("material glass") => MenuMaterial::Glass,
        _ => return Err(INVALID.into()),
    };
    let design = match lines.next_if(|s| s.starts_with("design ")) {
        None => Design::Island,
        Some(line) => Design::from_id(&line["design ".len()..]).ok_or(INVALID)?,
    };
    let wallpaper_blur = lines.next_if_eq(&"wallpaper-blur").is_some();
    let show_labels = lines.next_if_eq(&"labels-hidden").is_none();
    let family = lines
        .next_if(|s| s.starts_with("font "))
        .map(|line| line["font ".len()..].to_owned());
    let points = lines
        .next_if(|s| s.starts_with("points "))
        .map(|line| line["points ".len()..].parse::<u8>().map_err(|_| INVALID))
        .transpose()?;
    let mut hidden = BTreeSet::new();
    while let Some(line) = lines.next_if(|s| s.starts_with("hide ")) {
        let (id, key) = line
            .strip_prefix("hide ")
            .and_then(|s| s.split_once(' '))
            .ok_or(INVALID)?;
        if !hidden.insert((parse_scope(id)?, key.into())) {
            return Err(INVALID.into());
        }
    }
    let mut organization = Organization::default();
    while let Some(header) = lines.next() {
        let scope = parse_scope(header.strip_prefix("menu ").ok_or(INVALID)?)?;
        let nodes = read_nodes(&mut lines, 0)?;
        if organization.0.insert(scope, nodes).is_some() {
            return Err(INVALID.into());
        }
    }
    let prefs = Preferences {
        mode,
        material,
        design,
        wallpaper_blur,
        size,
        label_style,
        label_font: LabelFont { family, points },
        show_labels,
        badges,
        checkboxes,
        hidden,
        organization,
    };
    validate(&prefs)?;
    Ok(prefs)
}
