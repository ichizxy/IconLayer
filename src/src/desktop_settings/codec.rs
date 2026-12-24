//! Keep v2 until a user adds a rule requiring v3. The host enforces the same byte limit before reading.
use super::*;

pub const V1_LIMIT: u64 = 256 * 1024;
// Leave room to upgrade a full v1 record and set the largest desktop cell.
const SUBMENU: &str = "desktop-submenu";
pub const LIMIT: u64 =
    V1_LIMIT + "popup native off\ngrid 256 256\n".len() as u64 + SUBMENU.len() as u64 + 1;
pub const INVALID: &str = "桌面设置格式无效或版本不兼容，未覆盖原文件";

// Persist only opaque semantic identifiers. Never accept labels, verbs,
// paths or unconstrained provider data as settings keys.
pub(super) fn valid(key: &str) -> bool {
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
            } else if valid(line) || rules::user_key(line) {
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
    prefs.collection.validate().map_err(|_| INVALID)?;
    prefs.label_font.validate().map_err(|_| INVALID)?;
    if let Some((width, height)) = prefs.grid_spacing
        && (!GRID_RANGE.contains(&width) || !GRID_RANGE.contains(&height))
    {
        return Err(INVALID.into());
    }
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
                MenuNode::Item(key) if valid(key) || rules::user_key(key) => (),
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
        if let Some(nodes) = prefs.organization.trees.get(&scope) {
            if nodes.is_empty() {
                return Err(INVALID.into());
            }
            let mut folders = 0;
            check(nodes, 0, &mut keys, &mut folders)?;
        }
        let records = prefs.organization.rules.get(&scope);
        for key in keys.iter().filter(|k| rules::user_key(k)) {
            if prefs.user_action(scope, key).is_none() {
                return Err(INVALID.into());
            }
        }
        if let Some(records) = records {
            if records.values().filter(|r| r.action.is_some()).count() > rules::MAX_USERS {
                return Err(INVALID.into());
            }
            for (key, rule) in records {
                if *rule == rules::Rule::default() || (!valid(key) && !keys.contains(key.as_str()))
                {
                    return Err(INVALID.into());
                }
                rule.validate(key).map_err(|_| INVALID)?;
            }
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
    encode_version(prefs, false)
}

/// A file already migrated to v3 stays there, even after resetting the last scope.
pub fn encode_version(prefs: &Preferences, keep_v3: bool) -> AppResult<String> {
    validate(prefs)?;
    let version =
        if keep_v3 || !prefs.organization.rules.is_empty() || !prefs.collection.rows.is_empty() {
            3
        } else {
            2
        };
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
        "IconLayer {version}\nmode {mode}\npopup {renderer} {organize}\nsize {size}\nbadges {}\ncheckboxes {}\n",
        prefs.badges, prefs.checkboxes
    );
    if let Some((width, height)) = prefs.grid_spacing {
        text.push_str(&format!("grid {width} {height}\n"));
    }
    if prefs.desktop_submenu {
        text.push_str(SUBMENU);
        text.push('\n');
    }
    prefs.collection.write(&mut text);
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
    for (scope, nodes) in &prefs.organization.trees {
        text.push_str(&format!("menu {}\n", scope_id(*scope)));
        write_nodes(&mut text, nodes);
    }
    if version == 3 {
        text.push_str("rules\n");
        for (scope, records) in &prefs.organization.rules {
            for (key, rule) in records {
                let icon = match rule.icon {
                    None => "-",
                    Some(MenuIcon::Star) => "star",
                    Some(MenuIcon::Folder) => "folder",
                    Some(MenuIcon::Tool) => "tool",
                };
                let name = rule.name.as_deref().unwrap_or("");
                let (kind, target, args) = match &rule.action {
                    None => ("style", "", ""),
                    Some(UserAction::Separator) => ("separator", "", ""),
                    Some(UserAction::Application(path)) => ("app", path.as_str(), ""),
                    Some(UserAction::Folder(path)) => ("folder", path.as_str(), ""),
                    Some(UserAction::Command { target, args }) => {
                        ("command", target.as_str(), args.as_str())
                    }
                };
                text.push_str(&format!(
                    "{} {key} {icon} {kind}\t{name}\t{target}\t{args}\n",
                    scope_id(*scope)
                ));
            }
        }
        text.push_str("done\n");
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
    let header = lines.next();
    let v3 = header == Some("IconLayer 3");
    let legacy = match header {
        Some("IconLayer 1") if text.len() as u64 <= V1_LIMIT => true,
        Some("IconLayer 2" | "IconLayer 3") => false,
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
    let grid_spacing = if !legacy && let Some(line) = lines.next_if(|s| s.starts_with("grid ")) {
        let (w, h) = line["grid ".len()..].split_once(' ').ok_or(INVALID)?;
        Some((
            w.parse().map_err(|_| INVALID)?,
            h.parse().map_err(|_| INVALID)?,
        ))
    } else {
        None
    };
    let desktop_submenu = !legacy && lines.next_if_eq(&SUBMENU).is_some();
    let collection = if v3 {
        collection::Rules::read(&mut lines).ok_or(INVALID)?
    } else {
        Default::default()
    };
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
    while let Some(header) = lines.next_if(|s| s.starts_with("menu ")) {
        let scope = parse_scope(header.strip_prefix("menu ").ok_or(INVALID)?)?;
        let nodes = read_nodes(&mut lines, 0)?;
        if organization.trees.insert(scope, nodes).is_some() {
            return Err(INVALID.into());
        }
    }
    if v3 {
        if lines.next() != Some("rules") {
            return Err(INVALID.into());
        }
        loop {
            let line = lines.next().ok_or(INVALID)?;
            if line == "done" {
                break;
            }
            let mut fields = line.split('\t');
            let header = fields.next().ok_or(INVALID)?;
            let name = fields.next().ok_or(INVALID)?;
            let target = fields.next().ok_or(INVALID)?;
            let args = fields.next().ok_or(INVALID)?;
            if fields.next().is_some() {
                return Err(INVALID.into());
            }
            let mut parts = header.split(' ');
            let scope = parse_scope(parts.next().ok_or(INVALID)?)?;
            let key = parts.next().ok_or(INVALID)?;
            let icon = match parts.next().ok_or(INVALID)? {
                "-" => None,
                "star" => Some(MenuIcon::Star),
                "folder" => Some(MenuIcon::Folder),
                "tool" => Some(MenuIcon::Tool),
                _ => return Err(INVALID.into()),
            };
            let action = match (parts.next().ok_or(INVALID)?, target, args) {
                ("style", "", "") => None,
                ("separator", "", "") => Some(UserAction::Separator),
                ("app", path, "") => Some(UserAction::Application(path.into())),
                ("folder", path, "") => Some(UserAction::Folder(path.into())),
                ("command", target, args) => Some(UserAction::Command {
                    target: target.into(),
                    args: args.into(),
                }),
                _ => return Err(INVALID.into()),
            };
            let rule = rules::Rule {
                name: (!name.is_empty()).then(|| name.into()),
                icon,
                action,
            };
            if parts.next().is_some()
                || organization
                    .rules
                    .entry(scope)
                    .or_default()
                    .insert(key.into(), rule)
                    .is_some()
            {
                return Err(INVALID.into());
            }
        }
    }
    if lines.next().is_some() {
        return Err(INVALID.into());
    }
    let prefs = Preferences {
        collection,
        mode,
        menu_renderer,
        menu_organization: organize.unwrap_or(!hidden.is_empty() || !organization.trees.is_empty()),
        desktop_submenu,
        wallpaper_blur,
        size,
        grid_spacing,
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
