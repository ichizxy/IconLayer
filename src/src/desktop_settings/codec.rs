//! Read v1 or v2, write only v2. The host enforces the same byte limit before reading.
use super::*;

pub const V1_LIMIT: u64 = 256 * 1024;
// Even a full v1 record must have room for the extra line on upgrade.
const SUBMENU: &str = "desktop-submenu";
pub const LIMIT: u64 = V1_LIMIT + "popup native off\n".len() as u64 + SUBMENU.len() as u64 + 1;
pub const INVALID: &str = "桌面设置格式无效或版本不兼容，未覆盖原文件";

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
                        && (1..organization::MAX_NATIVE_DEPTH).contains(&parents.len())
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

pub fn encode(prefs: &Preferences) -> AppResult<String> {
    validate(prefs)?;
    let mode = prefs.mode.id();
    let size = match prefs.size {
        None => "system",
        Some(IconSize::Small) => "small",
        Some(IconSize::Medium) => "medium",
        Some(IconSize::Large) => "large",
    };
    let renderer = match prefs.menu_renderer {
        MenuRenderer::Native => "native",
        MenuRenderer::Custom => "custom",
    };
    let organize = if prefs.menu_organization { "on" } else { "off" };
    let mut text = format!(
        "IconLayer 2\nmode {mode}\npopup {renderer} {organize}\nsize {size}\nbadges {}\ncheckboxes {}\n",
        prefs.badges, prefs.checkboxes
    );
    if prefs.desktop_submenu {
        text.push_str(SUBMENU);
        text.push('\n');
    }
    prefs.icons.write(&mut text)?;
    match prefs.label_style {
        LabelStyle::Native => {}
        LabelStyle::Light => text.push_str("labels light\n"),
        LabelStyle::Dark => text.push_str("labels dark\n"),
    }
    // Keep the opt-in when the native theme hides the switch.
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

pub fn decode(text: &str) -> AppResult<Preferences> {
    if text.len() as u64 > LIMIT {
        return Err(INVALID.into());
    }
    let mut lines = text.lines();
    let legacy = match lines.next() {
        Some("IconLayer 1") if text.len() as u64 <= V1_LIMIT => true,
        Some("IconLayer 2") => false,
        _ => return Err(INVALID.into()),
    };
    let mode = lines
        .next()
        .and_then(|s| Mode::from_id(s.strip_prefix("mode ")?))
        .ok_or(INVALID)?;
    let (menu_renderer, organize) = if legacy {
        (MenuRenderer::legacy(mode), None)
    } else {
        let (renderer, organize) = lines
            .next()
            .and_then(|line| line.strip_prefix("popup ")?.split_once(' '))
            .ok_or(INVALID)?;
        let renderer = match renderer {
            "native" => MenuRenderer::Native,
            "custom" => MenuRenderer::Custom,
            _ => return Err(INVALID.into()),
        };
        let organize = match organize {
            "on" => true,
            "off" => false,
            _ => return Err(INVALID.into()),
        };
        (renderer, Some(organize))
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
    let desktop_submenu = !legacy && lines.next_if_eq(&SUBMENU).is_some();
    let mut icons = icons::Styles::default();
    let mut seen = BTreeSet::new();
    if !legacy {
        while let Some(line) = lines.next_if(|s| s.starts_with("crop ")) {
            let (scope, crop) = icons::Styles::parse_crop(line).ok_or(INVALID)?;
            if icons.crops.insert(scope, crop).is_some() {
                return Err(INVALID.into());
            }
        }
        while let Some(line) = lines.next_if(|s| s.starts_with("shape ")) {
            let (scope, shape) = icons::Styles::parse_shape(line).ok_or(INVALID)?;
            if icons.shapes.insert(scope, shape).is_some() {
                return Err(INVALID.into());
            }
        }
        while let Some(line) = lines.next_if(|s| s.starts_with("icons ")) {
            let (scope, style) = icons::Styles::parse(line).ok_or(INVALID)?;
            if !seen.insert(scope) {
                return Err(INVALID.into());
            }
            icons.set(scope, style);
        }
    }
    let label_style = match lines.next_if(|s| s.starts_with("labels ")) {
        None => LabelStyle::Native,
        Some("labels light") => LabelStyle::Light,
        Some("labels dark") => LabelStyle::Dark,
        _ => return Err(INVALID.into()),
    };
    // Legacy v1 pickers: validate once at their original positions but
    // never override mode or write these records back on the next edit.
    if legacy
        && let Some(line) = lines.next_if(|s| s.starts_with("material "))
        && !matches!(
            line,
            "material cloud" | "material acrylic" | "material glass"
        )
    {
        return Err(INVALID.into());
    }
    if legacy
        && let Some(line) = lines.next_if(|s| s.starts_with("design "))
        && !matches!(
            line,
            "design island" | "design deck" | "design index" | "design frost" | "design liquid"
        )
    {
        return Err(INVALID.into());
    }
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
        menu_renderer,
        menu_organization: organize.unwrap_or(!hidden.is_empty() || !organization.0.is_empty()),
        desktop_submenu,
        wallpaper_blur,
        size,
        icons,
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
