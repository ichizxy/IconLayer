//! Keys are for presentation preferences, never for resolving a command.
//! Neither file names nor changing shell command IDs are written to storage.
use super::*;
use crate::settings::{self, MenuEntry, MenuScope};
use std::collections::HashMap;

pub(in crate::menu) fn scope(items: &[Bound]) -> MenuScope {
    match items {
        [] => MenuScope::Desktop,
        [item] if shell::recycle::is_bin(item) => MenuScope::RecycleBin,
        [item] if item.version.is_none() => MenuScope::Other,
        [item] if item.version.is_some_and(|v| v.is_directory()) => MenuScope::Folder,
        [_] => MenuScope::File,
        _ => MenuScope::Multiple,
    }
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
pub(super) struct Path {
    pub key: String,
    pub trail: Vec<String>,
    subject: Option<String>,
}

impl Path {
    pub fn root(items: &[Bound]) -> Self {
        let subject = match items {
            [item] if item.version.is_some() => std::path::Path::new(&item.source)
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned),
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
        Self {
            key: entry.key.clone(),
            trail,
            subject: self.subject.clone(),
        }
    }
}

pub(super) fn standard(scope: MenuScope, verb: &str, label: &str) -> MenuEntry {
    MenuEntry {
        scope,
        key: key("", verb, 0),
        label: title(label),
        trail: vec![],
    }
}

pub(crate) fn default_entries() -> Vec<MenuEntry> {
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

pub(super) fn identify(scope: MenuScope, path: &Path, rows: &[Entry]) -> Vec<Option<MenuEntry>> {
    describe(scope, path, rows, None)
}

// A native popup may be revisited after filtering. Only that path can
// supply the original ordinals of an unchanged set of surviving siblings.
struct Survivor {
    slot: (u32, usize, HMENU),
    ordinal: usize,
}
#[derive(Default)]
pub(super) struct Survivors(HashMap<String, Vec<Survivor>>);

pub(super) fn describe(
    scope: MenuScope,
    path: &Path,
    rows: &[Entry],
    previous: Option<&mut Survivors>,
) -> Vec<Option<MenuEntry>> {
    let mut siblings = HashMap::<String, Vec<(usize, String)>>::new();
    let mut entries = vec![None; rows.len()];
    for (i, item) in rows.iter().enumerate() {
        if item.separator {
            continue;
        }
        let label = path.label(&item.name);
        if label.is_empty() {
            continue;
        }
        let semantic = if item.id == EMPTY_BIN || item.verb == Some("empty") {
            "empty".to_string()
        } else if let Some(verb) = &item.raw {
            verb.clone()
        } else {
            let kind = if item.child.is_invalid() {
                "leaf"
            } else {
                "group"
            };
            format!("{kind}:{}", label.to_lowercase())
        };
        siblings.entry(semantic).or_default().push((i, label));
    }
    let slot = |i: usize| (rows[i].id, rows[i].data, rows[i].child);
    let mut next = Survivors::default();
    for (semantic, positions) in siblings {
        let prior = previous
            .as_ref()
            .and_then(|p| p.0.get(&semantic))
            .filter(|old| {
                old.iter()
                    .map(|row| row.slot)
                    .eq(positions.iter().map(|(i, _)| slot(*i)))
            });
        let track = previous.is_some() && (positions.len() > 1 || prior.is_some());
        let mut retained = Vec::new();
        for (index, (i, mut label)) in positions.into_iter().enumerate() {
            let n = prior.map_or(index, |old| old[index].ordinal);
            if n != 0 {
                label.push_str(&format!(" ({})", n + 1));
            }
            let entry = MenuEntry {
                scope,
                key: key(&path.key, &semantic, n),
                label,
                trail: path.trail.clone(),
            };
            if track && !hidden(&entry) {
                retained.push(Survivor {
                    slot: slot(i),
                    ordinal: n,
                });
            }
            entries[i] = Some(entry);
        }
        // Keep only groups in which removal actually left an ordinal gap.
        if retained
            .last()
            .is_some_and(|row| row.ordinal >= retained.len())
        {
            next.0.insert(semantic, retained);
        }
    }
    if let Some(previous) = previous {
        *previous = next;
    }
    entries
}

pub(super) fn observe(entries: &[Option<MenuEntry>]) {
    let batch: Vec<_> = entries.iter().flatten().cloned().collect();
    settings::observe_menu(&batch);
}

pub(super) fn hidden(entry: &MenuEntry) -> bool {
    settings::hidden(entry.scope, &entry.key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpolated_archive_labels_do_not_key_on_the_current_file() {
        let caption = |subject: &str, label: &str| {
            let path = Path {
                subject: Some(subject.into()),
                ..Default::default()
            };
            let mut ids = identify(
                MenuScope::File,
                &path,
                &[Entry {
                    name: label.into(),
                    ..Default::default()
                }],
            );
            ids.pop().unwrap().unwrap()
        };
        let a = caption("alpha.txt", "添加到 \"alpha.7z\"");
        let b = caption("beta.txt", "添加到 \"beta.7z\"");
        let c = caption("beta.txt", "添加到 \"beta.zip\"");
        assert_eq!(a, b);
        assert_ne!(b.key, c.key);
        assert_eq!(a.label, "添加到 \"*.7z\"");
    }

    #[test]
    fn stable_keys_distinguish_ancestry_and_identical_siblings() {
        let file = MenuScope::File;
        let entry = |id, label: &str| Entry {
            id,
            name: label.into(),
            ..Default::default()
        };
        let root = Path::default();
        let first = identify(
            file,
            &root,
            &[entry(18, "A && B (&K)\tF8"), entry(55, "A && B")],
        );
        let a = first[0].as_ref().unwrap();
        let b = first[1].as_ref().unwrap();
        assert_eq!(a.label, "A & B");
        assert_ne!(a.key, b.key);
        let second = identify(file, &root, &[entry(1, "&A && B")]);
        assert_eq!(second[0].as_ref(), Some(a));
        let nested = identify(file, &root.child(a), &[entry(1, "&A && B")]);
        assert_ne!(nested[0].as_ref().unwrap().key, a.key);
        assert_eq!(nested[0].as_ref().unwrap().trail, ["A & B"]);
        for item in default_entries() {
            assert_eq!(item.key.len(), 17);
            assert!(
                item.key.starts_with('k') && item.key[1..].bytes().all(|b| b.is_ascii_hexdigit())
            );
        }
    }
}
