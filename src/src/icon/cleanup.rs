//! Cleanup is a separate, confirmed transaction. A failed bind does not
//! imply absence: even a default or ambiguous sibling protects the whole ID.
use super::*;
use crate::snapshot::{self, Source, Stamp};
use std::{
    ffi::OsString,
    fs::{self, File},
};

const STALE: &str = "桌面已改变或无法完整读取，未清理图标，请刷新后重试";

pub(crate) struct Cleanup {
    version: Option<Stamp>,
    // Count images, not the hard-link reservations removed with them.
    missing: HashMap<Vec<u8>, usize>,
}

struct Root {
    path: OsString,
    stamp: Stamp,
    _lease: File,
}

pub(crate) struct Confirmed {
    plan: Cleanup,
    source: Source,
    roots: Vec<Root>,
}

fn identity(item: &Bound) -> Option<Vec<u8>> {
    // Include offline objects, unlike the display binding path.
    Some(item.layout_item("", &item.source).key?.identity)
}

// Only use the already leased paths and their parent identities here.
// Neither binding nor reading attributes pumps Known-Folder COM, follows
// links or recalls contents. Hidden and unlisted children count too.
fn visit_entries(source: &Source, mut visit: impl FnMut(&Bound) -> AppResult<()>) -> AppResult<()> {
    for dir in source.roots() {
        for row in fs::read_dir(&dir.source).map_err(|_| STALE)? {
            let path = row.map_err(|_| STALE)?.path().into_os_string();
            let stamp = snapshot::stamp(&path).ok_or(STALE)?;
            let item = crate::Item {
                name: String::new(),
                source: path,
            };
            visit(&source.bind(&item, Some(stamp)))?;
        }
    }
    Ok(())
}

impl Store {
    pub(crate) fn unbound(&self, sources: &[Bound]) -> Option<Cleanup> {
        let mut missing = HashMap::new();
        for (key, art) in &self.entries {
            // Never offer removal of namespace objects (including both bin states).
            if art.is_some() && !key.leaf.is_empty() && key.identity.starts_with(b"entry:") {
                *missing.entry(key.identity.clone()).or_default() += 1;
            }
        }
        if missing.is_empty() {
            return None;
        }
        for item in sources {
            let id = identity(item)?;
            missing.remove(&id);
        }
        (!missing.is_empty()).then_some(Cleanup {
            version: self.version,
            missing,
        })
    }
}

impl Cleanup {
    pub(crate) fn count(&self) -> usize {
        self.missing.values().sum()
    }

    // Run outside the model borrow: resolving Known Folders can pump the owner STA.
    fn inspect(&mut self, source: &Source) -> AppResult<Vec<Root>> {
        if source.incomplete() {
            return Err(STALE.into());
        }
        let mut roots = vec![];
        for dir in source.roots() {
            let lease = dir.lock_directory().map_err(|_| STALE)?;
            let stamp = snapshot::stamp(&dir.source).ok_or(STALE)?;
            roots.push(Root {
                path: dir.source.clone(),
                stamp,
                _lease: lease,
            });
        }
        visit_entries(source, |item| {
            self.missing.remove(&identity(item).ok_or(STALE)?);
            Ok(())
        })?;
        for dir in source.roots() {
            dir.validate().map_err(|_| STALE)?;
        }
        validate(&roots)?;
        Ok(roots)
    }

    pub(crate) fn review(mut self, source: &Source) -> Option<Self> {
        self.inspect(source).ok()?;
        (!self.missing.is_empty()).then_some(self)
    }

    pub(crate) fn confirm(mut self, source: &Source) -> AppResult<Confirmed> {
        let count = self.count();
        let roots = self.inspect(source)?;
        if count == 0 || self.count() != count {
            return Err(STALE.into());
        }
        Ok(Confirmed {
            plan: self,
            source: source.clone(),
            roots,
        })
    }
}

fn validate(roots: &[Root]) -> AppResult<()> {
    if roots
        .iter()
        .any(|root| snapshot::stamp(&root.path) != Some(root.stamp))
    {
        return Err(STALE.into());
    }
    Ok(())
}

impl Confirmed {
    fn reject_returned(&self, item: &Bound) -> AppResult<()> {
        if self
            .plan
            .missing
            .contains_key(&identity(item).ok_or(STALE)?)
        {
            return Err(STALE.into());
        }
        Ok(())
    }

    pub(super) fn validate(&self) -> AppResult<()> {
        // Under the writer lock, after staging: two directory changes can
        // share a timestamp, so a matching stamp alone cannot prove absence.
        validate(&self.roots)?;
        visit_entries(&self.source, |item| self.reject_returned(item))?;
        validate(&self.roots)
    }

    pub(super) fn prune(
        &self,
        next: &mut store::Entries,
        sources: &[Bound],
        version: Option<Stamp>,
    ) -> AppResult<()> {
        if self.plan.version != version {
            return Err(store::CONFLICT.into());
        }
        for item in sources {
            self.reject_returned(item)?;
        }
        next.retain(|k, _| !self.plan.missing.contains_key(&k.identity));
        Ok(())
    }
}
