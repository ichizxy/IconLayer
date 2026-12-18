//! Adapt one live menu to presentation preferences. Slot data never enters storage.
use super::*;
use crate::settings::{self, MenuEntry, MenuScope};
use desktop_settings::catalog::identity::{self, Kind};
pub(super) use identity::{Path, file_verb, standard};
pub(crate) use identity::{default_entries, history_keys};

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

impl identity::Subject for Bound {
    fn file_name(&self) -> Option<&str> {
        self.version?;
        std::path::Path::new(&self.source).file_name()?.to_str()
    }
}

impl identity::Item for Entry {
    type Slot = (u32, usize, HMENU);

    fn row(&self) -> identity::Row<'_> {
        identity::Row {
            caption: &self.name,
            verb: self.raw.as_deref(),
            kind: if self.separator {
                Kind::Separator
            } else if self.child.is_invalid() {
                Kind::Leaf
            } else {
                Kind::Group
            },
            ansi: self.ansi,
            special: self.special,
            empty_bin: self.id == EMPTY_BIN || self.verb == Some("empty"),
        }
    }

    fn slot(&self) -> Self::Slot {
        (self.id, self.data, self.child)
    }

    fn matches_slot(&self, saved: &Self::Slot) -> bool {
        self.slot() == *saved
    }

    fn prohibited(&self) -> bool {
        files::prohibited(self.raw.as_deref(), true)
    }

    fn reserved(&self) -> bool {
        self.raw.as_deref().is_some_and(|v| {
            files::command(v).is_some() || matches!(v, "open" | "groupby" | "view" | "arrange")
        })
    }
}

pub(in crate::menu) fn observe_layout(verb: &str, label: &str) -> bool {
    let entry = identity::layout_entry(verb, label);
    settings::observe_menu(std::slice::from_ref(&entry));
    !hidden(&entry)
}

pub(super) fn identify(scope: MenuScope, path: &Path, rows: &[Entry]) -> Vec<Option<MenuEntry>> {
    describe(scope, path, rows, None)
}

pub(super) type Survivors = identity::Survivors<<Entry as identity::Item>::Slot>;

pub(super) fn describe(
    scope: MenuScope,
    path: &Path,
    rows: &[Entry],
    previous: Option<&mut Survivors>,
) -> Vec<Option<MenuEntry>> {
    identity::describe(scope, path, rows, previous, settings::migrate_key, hidden)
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
    use crate::settings::MenuOrigin;

    #[test]
    fn managed_empty_bin_and_shell_verb_share_the_original_preference() {
        let rows = [
            Entry {
                id: EMPTY_BIN,
                ..Default::default()
            },
            Entry {
                verb: Some("empty"),
                raw: Some("empty".into()),
                ..Default::default()
            },
        ];
        for mut row in rows {
            row.name = "清空".into();
            let entries = identify(MenuScope::RecycleBin, &Path::default(), &[row]);
            assert_eq!(entries[0].as_ref().unwrap().key, "kd1c2958bc06be56c");
        }
    }

    #[test]
    fn only_unique_canonical_children_can_be_collected() {
        let path = Path::default().child(&MenuEntry {
            origin: MenuOrigin::Branch(None),
            ..standard(MenuScope::File, "parent", "工具")
        });
        let origin = |raw: &str| {
            let mut entries = identify(
                MenuScope::File,
                &path,
                &[Entry {
                    name: "同名".into(),
                    raw: Some(raw.into()),
                    verb: known(raw),
                    ..Default::default()
                }],
            );
            entries.pop().unwrap().unwrap().origin
        };
        for raw in [
            "123",
            "0xf2",
            "显示名称",
            "execute me",
            "open",
            "view",
            "groupby",
            "arrange",
            "copyaspath",
            "deletepermanently",
            "rename",
            "copy",
            "paste",
            "cut",
            "delete",
            "empty",
            "emptyrecyclebin",
            "undo",
            "redo",
        ] {
            assert_eq!(origin(raw), MenuOrigin::Fixed, "{raw}");
        }
        assert_eq!(origin("vendor.unpack"), MenuOrigin::Leaf(path.keys));
    }

    #[test]
    fn interpolated_archive_labels_do_not_key_on_the_current_file() {
        struct File<'a>(&'a str);
        impl identity::Subject for File<'_> {
            fn file_name(&self) -> Option<&str> {
                Some(self.0)
            }
        }
        let caption = |subject: &str, label: &str| {
            let path = Path::root(&[File(subject)]);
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
        assert_eq!(a.key, "~k17e97131c4f401fc");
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
        assert_eq!(a.key, "~k190b7e9a928eda72");
        assert_eq!(b.key, "~k190b7f9a928edc25");
        assert_ne!(a.key, b.key);
        let second = identify(file, &root, &[entry(1, "&A && B")]);
        assert_eq!(second[0].as_ref(), Some(a));
        let nested = identify(file, &root.child(a), &[entry(1, "&A && B")]);
        assert_ne!(nested[0].as_ref().unwrap().key, a.key);
        assert_eq!(nested[0].as_ref().unwrap().key, "~k3f504ef4cc07297f");
        assert_eq!(nested[0].as_ref().unwrap().trail, ["A & B"]);
        for item in default_entries() {
            assert_eq!(item.key.len(), 17);
            assert!(
                item.key.starts_with('k') && item.key[1..].bytes().all(|b| b.is_ascii_hexdigit())
            );
        }
    }
}
