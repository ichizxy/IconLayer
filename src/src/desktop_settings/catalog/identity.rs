//! Stable presentation identities only. A preference key cannot authorize a command.
use crate::{MenuEntry, MenuOrigin, MenuScope};
use std::collections::HashMap;

/// Only the selected file name is needed, never a path or a live object.
pub trait Subject {
    fn file_name(&self) -> Option<&str>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Separator,
    Leaf,
    Group,
}

/// Borrow a caption and its canonical verb without copying the host's menu.
#[derive(Clone, Copy)]
pub struct Row<'a> {
    pub caption: &'a str,
    pub verb: Option<&'a str>,
    pub kind: Kind,
    pub ansi: bool,
    pub special: bool,
    pub empty_bin: bool,
}

impl Row<'_> {
    fn fallback(self, lowercase: &str) -> String {
        let kind = if self.kind == Kind::Group {
            "group"
        } else {
            "leaf"
        };
        format!("{kind}:{lowercase}")
    }
}

/// The host owns slot identity and verb classification. Slots are only
/// compared on a revisit of the same popup; they never enter a key.
pub trait Item {
    type Slot;

    fn row(&self) -> Row<'_>;
    fn slot(&self) -> Self::Slot;
    fn matches_slot(&self, saved: &Self::Slot) -> bool;
    /// Prohibited verbs cannot inherit an ANSI caption preference or move.
    fn prohibited(&self) -> bool;
    /// Reserved commands may have preferences, but stay in their native group.
    fn reserved(&self) -> bool;
}

fn title(label: &str) -> String {
    let label = label.split('\t').next().unwrap_or_default().trim();
    let mut name = label;
    if let Some((before, key)) = label.rsplit_once("(&")
        && key
            .strip_suffix(')')
            .is_some_and(|s| s.chars().count() == 1)
    {
        name = before.trim_end();
    }
    let mut out = String::new();
    let mut chars = name.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '&' {
            if !ch.is_control() {
                out.push(ch);
            }
        } else if chars.next_if_eq(&'&').is_some() {
            out.push('&');
        }
    }
    out
}

// A fixed, version-independent FNV-1a identifier. The path is an opaque
// parent key, and duplicate ordinals are local to identical siblings only.
fn key(parent: &str, semantic: &str, occurrence: usize) -> String {
    let source = format!("{parent}\0{semantic}\0{occurrence}");
    let id = source.bytes().fold(0xcbf29ce484222325u64, |n, b| {
        (n ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("k{id:016x}")
}

#[derive(Default, Clone)]
pub struct Path {
    pub key: String,
    pub trail: Vec<String>,
    pub keys: Vec<String>,
    fixed: bool,
    legacy: Option<String>,
    subject: Option<String>,
}

impl Path {
    pub fn root(items: &[impl Subject]) -> Self {
        let subject = match items {
            [item] => item.file_name().map(str::to_owned),
            _ => None,
        };
        Self {
            subject,
            ..Self::default()
        }
    }

    // Archive handlers often interpolate the selected name into a caption
    // instead of providing a verb. Keep action/format and not that name in
    // the catalog, so a preference follows the next selection as well.
    fn label(&self, caption: &str) -> String {
        let mut text = title(caption);
        if let Some(name) = self.subject.as_deref() {
            for quote in ['"', '“'] {
                let prefix = format!("{quote}{name}");
                if text.contains(&prefix) {
                    text = text.replace(&prefix, &format!("{quote}*"));
                } else if let Some((stem, _)) = name.rsplit_once('.')
                    && !stem.is_empty()
                {
                    text = text.replace(&format!("{quote}{stem}."), &format!("{quote}*."));
                }
            }
        }
        text
    }

    pub fn child(&self, entry: &MenuEntry) -> Self {
        let mut trail = entry.trail.clone();
        trail.push(entry.label.clone());
        let mut keys = self.keys.clone();
        keys.push(entry.key.clone());
        Self {
            key: entry.key.clone(),
            trail,
            keys,
            fixed: !matches!(entry.origin, MenuOrigin::Branch(_)),
            legacy: match &entry.origin {
                MenuOrigin::Branch(old) => old.clone(),
                _ => None,
            },
            subject: self.subject.clone(),
        }
    }

    pub fn root_path(&self) -> Self {
        Self {
            subject: self.subject.clone(),
            ..Self::default()
        }
    }
}

pub fn standard(scope: MenuScope, verb: &str, label: &str) -> MenuEntry {
    MenuEntry {
        scope,
        key: key("", verb, 0),
        label: title(label),
        trail: vec![],
        origin: MenuOrigin::Fixed,
    }
}

// These are preference namespaces, not Shell verbs. A NUL separator keeps
// even an identically named extension out of the management namespace.
pub fn file_verb(verb: &str) -> &str {
    match verb {
        "undo" => "file\0undo",
        "redo" => "file\0redo",
        _ => verb,
    }
}

fn layout_verb(verb: &str) -> String {
    format!("layout\0{verb}")
}

pub fn history_keys() -> [(String, String, String); 2] {
    ["undo", "redo"].map(|v| {
        (
            key("", v, 0),
            key("", file_verb(v), 0),
            key("", &layout_verb(v), 0),
        )
    })
}

pub fn layout_entry(verb: &str, label: &str) -> MenuEntry {
    let mut entry = standard(MenuScope::Desktop, &layout_verb(verb), label);
    entry.trail.push("桌面管理".into());
    entry.origin = MenuOrigin::Management;
    entry
}

pub fn default_entries() -> Vec<MenuEntry> {
    use MenuScope::*;
    let mut list = vec![];
    for scope in MenuScope::ALL {
        let mut add = |verb, label| list.push(standard(scope, verb, label));
        if scope != Desktop {
            add("open", "打开");
        }
        if scope == File {
            add("openas", "打开方式");
        }
        if scope == RecycleBin {
            add("empty", "清空回收站");
        }
        if matches!(scope, File | Folder | Multiple) {
            add("cut", "剪切");
            add("copy", "复制");
            add("delete", "删除");
        }
        if matches!(scope, Folder | File) {
            add("rename", "重命名");
        }
        if matches!(scope, Desktop | Folder) {
            add("paste", "粘贴");
            add("pastelink", "粘贴快捷方式");
        }
        if scope != Desktop {
            add("properties", "属性");
        }
    }
    list
}

// A native popup may be revisited after filtering. Only that path can
// supply the original ordinals of an unchanged set of surviving siblings.
struct Survivor<S> {
    slot: S,
    ordinal: usize,
}

pub struct Survivors<S>(HashMap<String, Vec<Survivor<S>>>);

impl<S> Default for Survivors<S> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

// A caption or a provider's numeric token is never enough to collect a leaf.
fn canonical_token(verb: &str) -> bool {
    verb.bytes().any(|b| b.is_ascii_alphabetic())
        && verb
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-{}".contains(&b))
        && !verb.starts_with("0x")
}

/// Describe one complete sibling set. Migrate a unique old key before the
/// host checks visibility, and leave observation to the caller after filtering.
pub fn describe<T: Item>(
    scope: MenuScope,
    path: &Path,
    rows: &[T],
    previous: Option<&mut Survivors<T::Slot>>,
    mut migrate: impl FnMut(MenuScope, &str, &str) -> bool,
    mut hidden: impl FnMut(&MenuEntry) -> bool,
) -> Vec<Option<MenuEntry>> {
    let mut siblings = HashMap::<String, Vec<(usize, String)>>::new();
    // A blank, disabled or owner-drawn alias still makes a verb ambiguous.
    let mut verbs = HashMap::new();
    let mut captions = HashMap::new();
    let legacy_parent = if path.keys.is_empty() {
        Some("")
    } else {
        path.legacy.as_deref()
    };
    let has_ansi = rows.iter().any(|item| item.row().ansi);
    let mut entries = vec![None; rows.len()];
    for (i, item) in rows.iter().enumerate() {
        let row = item.row();
        if row.kind == Kind::Separator {
            continue;
        }
        if let Some(verb) = row.verb {
            *verbs.entry(verb).or_insert(0) += 1;
        }
        let label = path.label(row.caption);
        if label.is_empty() {
            continue;
        }
        if has_ansi {
            *captions.entry(label.to_lowercase()).or_insert(0) += 1;
        }
        let semantic = if row.empty_bin {
            "empty".to_string()
        } else if let Some(verb) = row.verb {
            verb.to_owned()
        } else {
            row.fallback(&label.to_lowercase())
        };
        siblings.entry(semantic).or_default().push((i, label));
    }
    let mut next = Survivors::default();
    for (semantic, positions) in siblings {
        let prior = previous
            .as_ref()
            .and_then(|p| p.0.get(&semantic))
            .filter(|old| {
                old.len() == positions.len()
                    && old
                        .iter()
                        .zip(&positions)
                        .all(|(saved, (i, _))| rows[*i].matches_slot(&saved.slot))
            });
        let track = previous.is_some() && (positions.len() > 1 || prior.is_some());
        let unique = positions.len() == 1 && prior.is_none() && !path.fixed;
        let mut retained = Vec::new();
        for (index, (i, mut label)) in positions.into_iter().enumerate() {
            let n = prior.map_or(index, |old| old[index].ordinal);
            if n != 0 {
                label.push_str(&format!(" ({})", n + 1));
            }
            let item = &rows[i];
            let row = item.row();
            // A caption and even the first occurrence of a repeated verb
            // cannot identify a command in a later popup. Keep the old
            // hash for live bookkeeping only, in a non-serializable namespace.
            let reliable = unique
                && !row.special
                && n == 0
                && row.verb.is_none_or(|v| verbs[v] == 1)
                && (row.empty_bin
                    || row.verb.is_some_and(|v| {
                        canonical_token(v) || matches!(v, "file\0undo" | "file\0redo")
                    }));
            let mut current = key(
                path.key.strip_prefix('~').unwrap_or(&path.key),
                &semantic,
                n,
            );
            if !reliable {
                current.insert(0, '~');
            }
            // Before GCS_VERBA support these preferences used the caption
            // fallback. Translate only a one-to-one match, including its
            // old parent path. Never use the old key as a command binding.
            let legacy = legacy_parent.filter(|_| reliable).and_then(|parent| {
                if row.ansi {
                    let caption = label.to_lowercase();
                    if captions.get(&caption) != Some(&1) || item.prohibited() {
                        return None;
                    }
                    Some(key(parent, &row.fallback(&caption), 0))
                } else if parent != path.key {
                    Some(key(parent, &semantic, 0))
                } else if row.kind == Kind::Group {
                    Some(current.clone())
                } else {
                    None
                }
            });
            // A conflict at a parent invalidates the old path for all its
            // descendants, including those not expanded during that visit.
            let legacy = legacy.filter(|old| *old == current || migrate(scope, old, &current));
            let origin = if !reliable {
                MenuOrigin::Fixed
            } else if row.kind == Kind::Group {
                MenuOrigin::Branch(legacy)
            } else if !path.keys.is_empty()
                && row.verb.is_some_and(canonical_token)
                && !item.prohibited()
                && !item.reserved()
            {
                MenuOrigin::Leaf(path.keys.clone())
            } else {
                MenuOrigin::Fixed
            };
            let entry = MenuEntry {
                scope,
                key: current,
                label,
                trail: path.trail.clone(),
                origin,
            };
            if track && !hidden(&entry) {
                retained.push(Survivor {
                    slot: item.slot(),
                    ordinal: n,
                });
            }
            entries[i] = Some(entry);
        }
        // A lone survivor still needs its ambiguity proof even at ordinal
        // zero. Multiple survivors only need tracking when ordinals have gaps.
        if retained
            .last()
            .is_some_and(|row| retained.len() == 1 || row.ordinal >= retained.len())
        {
            next.0.insert(semantic, retained);
        }
    }
    if let Some(previous) = previous {
        *previous = next;
    }
    entries
}

#[cfg(test)]
mod tests;
