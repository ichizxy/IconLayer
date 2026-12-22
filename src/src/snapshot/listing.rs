//! One catalog in view order. Only collect builds columns; the desktop
//! borrows a contiguous item slice and the worker owns a separate baseline.
use super::*;
use std::sync::Arc;

pub(crate) struct Listing {
    items: Vec<Item>,
    stamps: Vec<Option<Stamp>>,
    parsing: Vec<OsString>,
}

impl Listing {
    pub(crate) fn collect(rows: impl IntoIterator<Item = Entry>) -> Self {
        let rows = rows.into_iter();
        let capacity = rows.size_hint().0;
        let mut result = Self {
            items: Vec::with_capacity(capacity),
            stamps: Vec::with_capacity(capacity),
            parsing: Vec::with_capacity(capacity),
        };
        for row in rows {
            result.items.push(row.item);
            result.stamps.push(row.version);
            result.parsing.push(row.parsing);
        }
        result
    }

    pub(crate) fn items(&self) -> &[Item] {
        &self.items
    }

    pub(crate) fn version(&self, id: usize) -> Option<Stamp> {
        self.stamps[id]
    }

    pub(crate) fn entry(&self, id: usize) -> Entry {
        Entry {
            item: self.items[id].clone(),
            version: self.stamps[id],
            parsing: self.parsing[id].clone(),
        }
    }

    pub(crate) fn baseline(&self) -> Arc<[Entry]> {
        (0..self.items.len()).map(|id| self.entry(id)).collect()
    }

    pub(crate) fn bind(&self, source: &Source, id: usize) -> Bound {
        source.bind(&self.items[id], self.stamps[id])
    }

    pub(crate) fn bindings(&self, source: &Source) -> Vec<Bound> {
        (0..self.items.len())
            .map(|id| self.bind(source, id))
            .collect()
    }

    pub(crate) fn layout_item(&self, source: &Source, id: usize) -> crate::model::LayoutItem {
        self.bind(source, id)
            .layout_item(&self.items[id].name, &self.parsing[id])
    }

    pub(crate) fn mapping_to(&self, next: &Self) -> Vec<Option<usize>> {
        mapping(&self.items, &self.stamps, &next.items, &next.stamps)
    }
}

impl Source {
    /// Only a display transition. History observes the original read, and
    /// bindings are always rebuilt from this source, including blocked rows.
    pub(crate) fn transition(
        &self,
        origin_changed: bool,
        old: &Listing,
        mut rows: Vec<Entry>,
    ) -> Option<(Listing, reconcile::Plan)> {
        let previous = reconcile::Previous::new(identities(&old.items, &old.stamps));
        let incomplete = self.incomplete();
        let disconnected = |name: &OsStr| incomplete && self.disconnected(name);
        previous.merge(
            &mut rows,
            |row| row.item.source.as_os_str(),
            incomplete,
            disconnected,
            |id| old.entry(id),
            |rows| self.unique(rows),
        );
        if !origin_changed
            && rows.len() == old.items.len()
            && rows.iter().enumerate().all(|(id, row)| {
                row.item == old.items[id]
                    && row.version == old.stamps[id]
                    && row.parsing == old.parsing[id]
            })
        {
            return None;
        }
        let current = rows
            .iter()
            .map(|row| observation(&row.item, &row.version, disconnected));
        let plan = previous.plan(
            current,
            origin_changed,
            |prior, id| {
                Path::new(&old.items[prior].source).parent()
                    == Path::new(&rows[id].item.source).parent()
            },
            |prior, id| old.parsing[prior] == rows[id].parsing,
        );
        Some((Listing::collect(rows), plan))
    }
}
