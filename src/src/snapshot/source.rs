//! One complete enumeration per origin. Never infer deletions from a
//! failed origin or follow a directory link to discover more icons.
use super::*;
use crate::live;
pub(super) mod inventory;
use std::{
    collections::{HashMap, HashSet},
    os::windows::fs::MetadataExt,
    sync::{Arc, Mutex},
};

// A Known Folder is a moving name. Keep its resolver in every outstanding
// command, including child items and the blank-space root, not just in the
// next enumeration. A healthy folder may no longer be the desktop.
#[derive(Debug, Clone)]
pub(super) enum Locator {
    Known { public: bool },
    Fixture(Arc<Mutex<Option<OsString>>>),
}

impl PartialEq for Locator {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Known { public: a }, Self::Known { public: b }) => a == b,
            (Self::Fixture(a), Self::Fixture(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Locator {
    pub(super) fn resolve(&self) -> AppResult<OsString> {
        match self {
            Self::Known { public } => shell::desktop_directory(*public),
            Self::Fixture(p) => p
                .lock()
                .ok()
                .and_then(|path| path.clone())
                .ok_or("定位不可用".into()),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Visibility {
    pub hidden: bool,
    pub protected: bool,
    pub extensions: bool,
}

impl Visibility {
    pub fn visible(self, attributes: u32) -> bool {
        let hidden = attributes & FILE_ATTRIBUTE_HIDDEN.0 != 0;
        !hidden || (self.hidden && (attributes & FILE_ATTRIBUTE_SYSTEM.0 == 0 || self.protected))
    }
    fn label(self, raw: &OsStr, shell: Option<&str>, directory: bool) -> String {
        // The Shell knows which extensions are registered and which
        // should never be shown. A missing hint never strips unknown suffixes.
        if let Some(display) = shell
            && (directory
                || !self.extensions
                || Path::new(raw)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        {
            return display.to_string();
        }
        raw.to_string_lossy().into_owned()
    }
}

pub(super) fn deferred(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_OFFLINE.0
            | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0
            | FILE_ATTRIBUTE_REPARSE_POINT.0)
        != 0
}

#[derive(Clone, PartialEq)]
pub struct Entry {
    pub item: Item,        // displayed label and absolute operation path
    pub parsing: OsString, // namespace identity, including virtual entries
    pub version: Option<Stamp>,
}
impl Entry {
    pub fn from_item(item: Item) -> Self {
        let parsing = item.source.clone();
        let version = stamp(&parsing);
        Self {
            item,
            parsing,
            version,
        }
    }
}

#[derive(Clone)]
pub struct Source {
    pub dir: OsString,
    pub layer: bool,
    pub root: Bound,
    public: Option<Bound>,
    supplied: Vec<Item>,
    unavailable: HashSet<OsString>,
    missing_namespace: bool,
    // Namespace enumeration can include virtual objects disabled in
    // Explorer. Retain those exclusions, not a permanent desktop allowlist.
    unlisted: HashMap<OsString, Option<Stamp>>,
}

impl Source {
    fn roots_at(
        primary: &Path,
        public: Option<&Path>,
        layer: bool,
        supplied: Vec<Item>,
    ) -> AppResult<Self> {
        // Keep both locators even if they currently designate one
        // directory: the next redirection can separate them again.
        let bind = |path: &Path, shared: bool| -> AppResult<Bound> {
            let mut b = Bound::directory(path)?;
            if layer {
                b.locator = Some(Locator::Known { public: shared });
            } else if public.is_some() {
                b.locator = Some(Locator::Fixture(Arc::new(Mutex::new(Some(path.into())))));
            }
            Ok(b)
        };
        let root = bind(primary, false)?;
        let public = public.map(|p| bind(p, true)).transpose()?;
        Ok(Self {
            dir: primary.into(),
            layer,
            root,
            public,
            supplied,
            unavailable: HashSet::new(),
            missing_namespace: false,
            unlisted: HashMap::new(),
        })
    }

    pub fn new(items: &[Item], layer: bool) -> AppResult<Self> {
        if layer {
            if crate::session::isolated() {
                return Err("隔离会话不能访问真实桌面".into());
            }
            let personal = shell::desktop_directory(false)?;
            let public = shell::desktop_directory(true)?;
            return Self::roots_at(Path::new(&personal), Some(Path::new(&public)), true, vec![]);
        }
        let root = items
            .first()
            .and_then(|i| Path::new(&i.source).parent())
            .ok_or("缺少隔离目录")?;
        let supplied = items
            .iter()
            .filter(|i| {
                !Path::new(&i.source).is_absolute()
                    || i.name == fixture::MISSING_NAME && stamp(&i.source).is_none()
            })
            .cloned()
            .collect();
        Self::roots_at(root, None, false, supplied)
    }

    pub(crate) fn layout_fixture(items: &[Item], unresolved: Option<usize>) -> AppResult<Self> {
        if !crate::session::isolated() {
            return Err("仅允许隔离布局测试".into());
        }
        let mut source = Self::new(items, false)?;
        if let Some(id) = unresolved {
            source
                .unavailable
                .insert(items.get(id).ok_or("无效的隔离样本")?.source.clone());
        }
        source.root.locator = Some(Locator::Fixture(Arc::new(Mutex::new(Some(
            source.dir.clone(),
        )))));
        Ok(source)
    }
    pub fn isolated(primary: &Path, public: &Path, supplied: Vec<Item>) -> AppResult<Self> {
        let parent = primary.parent().ok_or("缺少隔离根")?;
        if !crate::session::isolated()
            || public.parent() != Some(parent)
            || parent.parent() != Some(fixture::target()?.as_path())
            || !parent
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("sync-"))
            || supplied.iter().any(|i| {
                let path = Path::new(&i.source);
                !matches!(path.parent(), Some(p) if p == primary || p == public)
                    && !i
                        .source
                        .eq_ignore_ascii_case("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}")
            })
        {
            return Err("仅允许隔离同步夹具".into());
        }
        let _lease = Bound::directory(parent)?.lock_directory()?;
        Self::roots_at(primary, Some(public), false, supplied)
    }

    pub fn check_redirect(&self, public: bool, target: Option<&Path>) -> AppResult<()> {
        if !crate::session::isolated()
            || self.layer
            || target.is_some_and(|path| {
                path.parent() != Path::new(&self.dir).parent() || path.file_name().is_none()
            })
        {
            return Err("只能重定向至隔离同步夹具同级目录".into());
        }
        let binding = if public {
            self.public.as_ref()
        } else {
            Some(&self.root)
        };
        let Some(Locator::Fixture(locator)) = binding.and_then(|r| r.locator.as_ref()) else {
            return Err("同步夹具未绑定".into());
        };
        *locator.lock().map_err(|_| "定位不可用")? =
            target.map(Path::as_os_str).map(OsStr::to_owned);
        Ok(())
    }

    pub fn roots(&self) -> impl Iterator<Item = &Bound> {
        std::iter::once(&self.root).chain(self.public.iter())
    }

    pub fn disconnected(&self, name: &OsStr) -> bool {
        let path = Path::new(name);
        (!path.is_absolute() && self.missing_namespace)
            || self.unavailable.contains(name)
            || path
                .parent()
                .is_some_and(|p| self.unavailable.contains(p.as_os_str()))
    }

    pub fn incomplete(&self) -> bool {
        self.missing_namespace || !self.unavailable.is_empty() || self.roots().any(|r| r.blocked)
    }

    pub fn origin_changed(&self, old: &Self) -> bool {
        self.missing_namespace != old.missing_namespace
            || self.unavailable != old.unavailable
            || self.root != old.root
            || self.public != old.public
    }

    pub fn bind(&self, item: &Item, version: Option<Stamp>) -> Bound {
        let parent = self
            .roots()
            .filter(|r| Path::new(&item.source).parent() == Some(Path::new(&r.source)))
            .min_by_key(|r| r.blocked);
        Bound {
            source: item.source.clone(),
            version,
            parent: parent.cloned().map(Arc::new),
            locator: None,
            blocked: self.disconnected(&item.source),
        }
    }

    pub fn initial(&mut self, items: Vec<Item>) -> AppResult<Vec<Entry>> {
        if !self.layer && self.public.is_none() {
            let mut rows: Vec<_> = items.into_iter().map(Entry::from_item).collect();
            // An isolated layout fixture can simulate one failed stamp on
            // the initial scan. The next scan reads the actual file again.
            for row in &mut rows {
                if self.unavailable.contains(&row.item.source) {
                    row.version = None;
                }
            }
            return Ok(rows);
        }
        let entries = self.read();
        if self.missing_namespace || self.roots().any(|r| r.blocked) {
            return Err("无法确认完整初始目录，保留原图层".into());
        }
        Ok(entries)
    }

    pub fn read(&mut self) -> Vec<Entry> {
        self.read_from(None, enumerate)
    }

    pub(crate) fn omit_initial(&mut self, row: Entry) {
        self.unlisted.insert(row.item.source, row.version);
    }

    // Re-enumerate for every due notification and safety sweep, comparing
    // old entries in bulk. Changed rows, uncertain sources, F5 and command
    // validation still open individual handles.
    pub(crate) fn reconcile(&mut self, previous: &HashMap<OsString, Stamp>) -> Vec<Entry> {
        self.read_from(Some(previous), enumerate)
    }

    pub(crate) fn poll(
        &mut self,
        baseline: &[Entry],
        recent_hint: bool,
    ) -> Option<(Vec<Entry>, bool)> {
        if self.unchanged(baseline, recent_hint) {
            return None;
        }
        let previous = baseline
            .iter()
            .filter_map(|row| row.version.map(|v| (row.item.source.clone(), v)))
            .collect();
        let before = self.clone();
        let rows = self.reconcile(&previous);
        let changed = self.origin_changed(&before);
        if self.layer && !self.incomplete() && !changed && same_rows(baseline, &rows) {
            // Like an unchanged filesystem sweep, avoid a UI-thread merge.
            return None;
        }
        Some((rows, changed))
    }

    // A namespace hint is only safe for the file observed *before* asking
    // the Shell for its label. Recheck that file now; enumerate() independently
    // verifies it again afterwards. Never hold a child handle across COM.
    pub(crate) fn shell_recheck<'a>(
        &'a self,
        previous: Option<&'a HashMap<OsString, Stamp>>,
    ) -> impl Fn(&OsStr) -> Option<Stamp> + 'a {
        let roots: Vec<_> = self
            .roots()
            .filter(|_| previous.is_some())
            .filter_map(|root| Some((&root.source, inventory::ShellRoot::capture(root)?)))
            .collect();
        move |source| {
            let old = previous?.get(source)?;
            if !old.local() || old.is_directory() {
                return None;
            }
            let path = Path::new(source);
            let parent = path.parent()?.as_os_str();
            let leaf = path.file_name()?;
            let (_, root) = roots.iter().find(|(dir, _)| *dir == parent)?;
            root.recheck(leaf, old).then_some(*old)
        }
    }

    // A plain filesystem catalog has no independent Shell labels or virtual
    // members to discover. Compare it without allocating a second listing.
    // Unknown, hidden, redirected or ambiguous entries take the normal path.
    pub(crate) fn unchanged(&self, rows: &[Entry], recent_hint: bool) -> bool {
        use std::os::windows::ffi::OsStrExt;

        if self.layer || !self.supplied.is_empty() || self.incomplete() {
            return false;
        }
        let estimate = rows.len().div_ceil(self.roots().count());
        let mut wide = Vec::new();
        let mut seen = 0;
        for root in self.roots() {
            let Ok(lease) = root.lock_directory() else {
                return false;
            };
            let Some(mut files) = inventory::children_wide(root, estimate) else {
                return false;
            };
            for row in rows {
                let path = Path::new(&row.item.source);
                if path.parent().map(Path::as_os_str) != Some(root.source.as_os_str()) {
                    continue;
                }
                let (Some(leaf), Some(version)) = (path.file_name(), row.version) else {
                    return false;
                };
                wide.clear();
                wide.extend(leaf.encode_wide());
                if !version.local()
                    || version.is_directory()
                    || files.remove(&wide) != Some(version)
                    || row.parsing != row.item.source
                    || leaf.to_string_lossy() != row.item.name
                    // Only a duplicate Shell hint can use the recent sweep.
                    // It never postpones the next by-name hard-link check.
                    || (!recent_hint && !inventory::single_unchanged(&lease, &wide, &version))
                {
                    return false;
                }
                seen += 1;
            }
            if !files.is_empty() || !root.valid() {
                return false;
            }
        }
        seen == rows.len()
    }

    fn read_from(
        &mut self,
        previous: Option<&HashMap<OsString, Stamp>>,
        enumerate: impl Fn(
            &Bound,
            Visibility,
            &HashMap<OsString, Entry>,
            Option<&HashMap<OsString, Stamp>>,
        ) -> AppResult<Vec<Entry>>,
    ) -> Vec<Entry> {
        self.unavailable.clear();
        self.missing_namespace = false;
        let settings = if self.layer {
            shell::visibility()
        } else {
            Visibility {
                hidden: false,
                protected: false,
                extensions: true,
            }
        };
        let namespace = if self.layer {
            let namespace = live::desktop_items(settings, self.shell_recheck(previous));
            match namespace {
                Ok(entries) => entries,
                Err(_) => {
                    self.missing_namespace = true;
                    vec![]
                }
            }
        } else {
            self.supplied
                .iter()
                .cloned()
                .map(|item| Entry {
                    parsing: item.source.clone(),
                    item,
                    version: None,
                })
                .collect()
        };
        let mut hints = HashMap::new();
        let mut entries = Vec::new();
        let mut virtuals = HashSet::new();
        for row in namespace {
            if Path::new(&row.item.source).is_absolute() {
                hints.insert(row.item.source.clone(), row);
            } else if virtuals.insert(row.parsing.to_ascii_uppercase()) {
                entries.push(row);
            }
        }

        for public in [false, true] {
            let root = if public {
                let Some(root) = &self.public else { continue };
                root
            } else {
                &self.root
            };
            // Follow explicit Known Folder redirection, never a new object
            // under the same path. Adopt a new origin only after a full scan.
            let next = match root.locator.as_ref() {
                Some(locator) => locator.resolve(),
                None => Ok(root.source.clone()),
            }
            .and_then(|dir| {
                let mut binding = if dir == root.source {
                    root.clone()
                } else {
                    Bound::directory(Path::new(&dir))?
                };
                binding.locator.clone_from(&root.locator);
                binding.blocked = false;
                Ok(binding)
            });
            match next.and_then(|binding| {
                let rows = enumerate(&binding, settings, &hints, previous)?;
                Ok((binding, rows))
            }) {
                Ok((binding, rows)) => {
                    if public {
                        self.public = Some(binding);
                    } else {
                        self.dir = binding.source.clone();
                        self.root = binding;
                    }
                    for row in &rows {
                        if row.version.is_none() {
                            self.unavailable.insert(row.item.source.clone());
                        }
                    }
                    entries.extend(rows);
                }
                Err(_) => {
                    let mut stale = root.clone();
                    stale.blocked = true;
                    self.unavailable.insert(stale.source.clone());
                    if public {
                        self.public = Some(stale);
                    } else {
                        self.root = stale;
                    }
                }
            }
        }
        // An available alias remains authoritative for its own children;
        // it cannot authorize background actions of a disconnected primary.
        for root in std::iter::once(&self.root).chain(&self.public) {
            if !root.blocked {
                self.unavailable.remove(&root.source);
            }
        }
        // Paths in an injected namespace are hints, not additional items.
        // The original preview alone has a deliberately missing sample.
        if !self.layer && self.public.is_none() && !self.incomplete() {
            for row in hints
                .into_values()
                .filter(|r| r.item.name == fixture::MISSING_NAME)
            {
                if !entries
                    .iter()
                    .any(|e| e.item.source.eq_ignore_ascii_case(&row.item.source))
                {
                    entries.push(row);
                }
            }
        }
        self.unique(&mut entries);
        entries
    }

    // Known Folders can be two spellings of the same physical directory.
    // Only then compare exact leaf names (never file IDs: two hard links
    // are two icons). Live rows precede retained offline rows.
    pub(crate) fn unique(&self, entries: &mut Vec<Entry>) {
        let shared = self
            .public
            .as_ref()
            .and_then(|r| r.version.zip(self.root.version))
            .is_some_and(|(a, b)| a.same_file(&b));
        let mut seen = HashSet::new();
        entries.retain(|row| {
            if let Some(before) = self.unlisted.get(&row.item.source) {
                // Replacing a file at the same path is a new desktop item.
                match (*before, row.version) {
                    (_, None) => return false,
                    (Some(a), Some(b)) if a.same_file(&b) => return false,
                    _ => {}
                }
            }
            let key = Path::new(&row.item.source);
            if shared
                && key.is_absolute()
                && let Some(leaf) = key.file_name()
            {
                return seen.insert((true, leaf.to_owned()));
            }
            seen.insert((false, row.item.source.clone()))
        });
    }

    pub fn placeholder(&self, name: &OsStr, version: Option<Stamp>) -> bool {
        version.is_none()
            && self.public.is_none()
            && self
                .supplied
                .iter()
                .any(|i| i.source == name && i.name == fixture::MISSING_NAME)
    }
}

// Reconciliation restores prior order for all existing paths. An unchanged
// catalog can therefore arrive in a different directory or namespace order.
fn same_rows(before: &[Entry], now: &[Entry]) -> bool {
    if before.len() != now.len() {
        return false;
    }
    let mut index: HashMap<_, _> = before.iter().map(|row| (&row.item.source, row)).collect();
    now.iter()
        .all(|row| index.remove(&row.item.source) == Some(row))
}

fn enumerate(
    root: &Bound,
    settings: Visibility,
    hints: &HashMap<OsString, Entry>,
    previous: Option<&HashMap<OsString, Stamp>>,
) -> AppResult<Vec<Entry>> {
    let lease = root.lock_directory()?;
    let inventory = previous.and_then(|_| inventory::read(root));
    let mut entries = Vec::new();
    for entry in fs::read_dir(&root.source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let attributes = entry
            .metadata()
            .map_err(|e| e.to_string())?
            .file_attributes();
        let source = entry.path().into_os_string();
        let old = previous.and_then(|map| map.get(&source)).copied();
        let batch = inventory
            .as_ref()
            .and_then(|map| map.get(&entry.file_name()))
            .copied();
        let hint = hints.get(&source);
        if let Some(row) = resolve(&lease, source, attributes, settings, old, batch, hint) {
            entries.push(row);
        }
    }
    root.validate()?;
    Ok(entries)
}

fn resolve(
    lease: &fs::File,
    source: OsString,
    attributes: u32,
    settings: Visibility,
    old: Option<Stamp>,
    batch: Option<Stamp>,
    hint: Option<&Entry>,
) -> Option<Entry> {
    if deferred(attributes) && !settings.visible(attributes) {
        return None;
    }
    let leaf = Path::new(&source).file_name()?;
    // Both directory APIs can see the same stale NTFS hard-link record.
    // A second link can also have been added since the previous handle
    // closed. Ask about this leaf now, not just its directory entry.
    let version = old
        .filter(|v| {
            v.local()
                && !v.is_directory()
                && v.attributes == attributes
                && Some(*v) == batch
                && hint.and_then(|row| row.version).is_none_or(|s| s == *v)
                && inventory::single_unchanged(lease, &HSTRING::from(leaf), v)
        })
        .or_else(|| stamp(&source));
    let attributes = version.map_or(attributes, |v| v.attributes);
    if !settings.visible(attributes) {
        return None;
    }
    // A stale Shell enumeration must not label a replacement file
    // with the earlier object's friendly name or parsing identity.
    let hint = hint.filter(|row| row.version.is_none() || row.version == version);
    let name = settings.label(
        leaf,
        hint.map(|n| n.item.name.as_str()),
        attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
    );
    let parsing = hint.map_or_else(|| source.clone(), |n| n.parsing.clone());
    Some(Entry {
        item: Item { name, source },
        parsing,
        version,
    })
}

#[cfg(test)]
mod aliases;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reordered_entries_are_unchanged_but_shell_labels_and_virtuals_are_not() {
        let entry = |name: &str, source: &str| Entry {
            item: Item {
                name: name.into(),
                source: source.into(),
            },
            parsing: source.into(),
            version: None,
        };
        let rows = [entry("a", r"C:\icons\a.txt"), entry("other", "::object")];
        let mut next = [rows[1].clone(), rows[0].clone()];
        assert!(same_rows(&rows, &next));
        next[0].parsing.push("-new");
        assert!(!same_rows(&rows, &next));
        next[0] = rows[1].clone();
        next[1].item.name.push_str(".txt");
        assert!(!same_rows(&rows, &next));
        next[1] = next[0].clone();
        assert!(!same_rows(&rows, &next));
        assert!(!same_rows(&rows, &rows[..1]));
    }

    #[test]
    fn display_rules_do_not_modify_operation_paths() {
        let mut v = Visibility {
            hidden: false,
            protected: false,
            extensions: false,
        };
        let hidden = FILE_ATTRIBUTE_HIDDEN.0;
        let system = FILE_ATTRIBUTE_SYSTEM.0;
        assert!(v.visible(system));
        assert!(!v.visible(hidden));
        v.hidden = true;
        assert!(v.visible(hidden));
        assert!(!v.visible(hidden | system));
        v.protected = true;
        assert!(v.visible(hidden | system));
        let raw = OsStr::new("季度.txt");
        assert_eq!(v.label(raw, Some("季度"), false), "季度");
        assert_eq!(v.label(raw, None, false), "季度.txt");
        v.extensions = true;
        assert_eq!(v.label(raw, Some("季度"), false), "季度.txt");
        assert_eq!(v.label(OsStr::new("程序.lnk"), Some("程序"), false), "程序");
        assert_eq!(v.label(OsStr::new("Folder"), Some("目录"), true), "目录");
    }

    #[test]
    fn sweeps_keep_exact_leaf_names_across_buffers_and_origins() -> AppResult<()> {
        crate::session::isolate();
        let dir = fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        fs::create_dir(&primary).unwrap();
        fs::create_dir(&public).unwrap();
        for path in [
            primary.join("图片🎨-e\u{301}.txt"),
            primary.join("图片🎨-é.txt"),
            primary.join("x"),
            public.join("x"),
        ] {
            fs::write(path, b"same").unwrap();
        }
        let mut source = Source::isolated(&primary, &public, vec![])?;
        let mut rows = source.read();
        assert_eq!(rows.len(), 4);
        rows.sort_by_key(|r| std::cmp::Reverse(r.item.name.len()));
        let mut by_name = true;
        for root in source.roots() {
            let Some(files) = inventory::read(root) else {
                assert!(!source.unchanged(&rows, true));
                return Ok(());
            };
            let lease = root.lock_directory()?;
            for (name, stamp) in files {
                if !stamp.is_directory() {
                    by_name &= inventory::single_unchanged(&lease, &HSTRING::from(&name), &stamp);
                }
            }
        }
        assert!(source.unchanged(&rows, true));
        assert_eq!(source.unchanged(&rows, false), by_name);
        let mut duplicate = rows.clone();
        duplicate[1] = duplicate[0].clone();
        assert!(!source.unchanged(&duplicate, true));
        let path = primary.join("x");
        fs::rename(&path, dir.join("previous")).unwrap();
        fs::write(&path, b"same").unwrap();
        assert!(!source.unchanged(&rows, true));
        assert!(!source.unchanged(&rows, false));
        Ok(())
    }

    #[test]
    fn denied_enumeration_does_not_authorize_a_write_or_block_the_other_origin() {
        crate::session::isolate();
        let dir = fixture::fresh_dir("sync").unwrap();
        let a = dir.join("a");
        let b = dir.join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(a.join("old"), b"preserve").unwrap();
        let mut source = Source::isolated(&a, &b, Vec::new()).unwrap();
        let old = source.read().pop().unwrap();
        fs::write(b.join("new"), b"live").unwrap();
        let rows = source.read_from(None, |root, settings, hints, previous| {
            if root.source == a.as_os_str() {
                return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).to_string());
            }
            enumerate(root, settings, hints, previous)
        });
        assert!(source.disconnected(&old.item.source));
        assert!(source.bind(&old.item, old.version).validate().is_err());
        assert!(source.root.lock_directory().is_err());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].item.source, b.join("new").as_os_str());
        assert_eq!(source.read().len(), 2);
        assert!(!source.incomplete());
        assert_eq!(fs::read(&old.item.source).unwrap(), b"preserve");
    }

    #[test]
    fn simulated_offline_recall_and_reparse_attributes_are_metadata_only() {
        for attr in [
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_REPARSE_POINT,
        ] {
            assert!(deferred(attr.0 | FILE_ATTRIBUTE_ARCHIVE.0));
        }
        assert!(!deferred(FILE_ATTRIBUTE_ARCHIVE.0));
    }
}
