//! Reorder presentation rows, not Shell menu slots. The original projection
//! retains every proof, lazy parent and bitmap for the whole session.
use super::*;
use crate::pixels::Dib;
use crate::settings::{self, MenuNode, MenuScope};
use std::collections::{HashMap, HashSet};

// One stock image per popup. Both presenters borrow it; release it only
// after the last window and HMENU have closed, just like provider bitmaps.
pub(super) fn assign(rows: &mut [Row], bitmap: HBITMAP) {
    for row in rows.iter_mut().filter(|r| r.folder) {
        row.bitmap = bitmap;
        assign(&mut row.children, bitmap);
    }
}

pub(super) fn folder_icon(rows: &mut [Row], owner: HWND) -> Option<Dib> {
    if !rows.iter().any(|r| r.folder) {
        return None;
    }
    let mut stock = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(owner) }.max(96);
    let edge = (16 * dpi as i32 + 48) / 96;
    let mut dib = Dib::new(edge, edge).ok()?;
    unsafe {
        SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICON | SHGSI_SMALLICON, &mut stock).ok()?;
        let drawn = DrawIconEx(dib.dc, 0, 0, stock.hIcon, edge, edge, 0, None, DI_NORMAL);
        let _ = DestroyIcon(stock.hIcon);
        drawn.ok()?;
    }
    assign(rows, dib.unselect());
    Some(dib)
}

#[derive(Default)]
pub(super) struct Rows(Vec<(String, Row)>);

impl Rows {
    pub(super) fn push(&mut self, key: String, row: Row) {
        self.0.push((key, row));
    }

    pub(super) fn open_with(&mut self, key: String, row: Row, choices: &[Choice]) {
        let at = self
            .0
            .iter()
            .position(|(_, r)| r.command.is_some_and(|i| choices[i].tag() == "open"))
            .map_or(0, |p| p + 1);
        self.0.insert(at, (key, row));
    }

    pub(super) fn separator(&mut self) {
        if self.0.last().is_some_and(|(_, r)| !r.separator()) {
            self.push(String::new(), Row::default());
        }
    }

    pub(super) fn finish(
        mut self,
        root: bool,
        scope: MenuScope,
        projection: &mut project::Projection,
    ) -> Vec<Row> {
        if self.0.last().is_some_and(|(_, r)| r.separator()) {
            self.0.pop();
        }
        if root && settings::organized(scope) {
            let mut seen = HashSet::new();
            let keys = self
                .0
                .iter()
                .filter(|(k, row)| !row.separator() && seen.insert(k))
                .map(|(k, _)| k.clone())
                .collect::<Vec<_>>();
            if let Some(tree) = settings::arrangement(scope, &keys) {
                return self.arrange(&tree, scope, projection);
            }
        }
        self.0.into_iter().map(|(_, r)| r).collect()
    }

    fn arrange(
        self,
        tree: &[MenuNode],
        scope: MenuScope,
        projection: &mut project::Projection,
    ) -> Vec<Row> {
        let mut slots = Slots::new();
        let mut section = 0;
        for (key, row) in self.0 {
            if row.separator() {
                section += 1;
            } else {
                // A key groups preferences only: never overwrite a live
                // row if the provider and a local fallback share a key.
                slots.entry(key).or_default().push((section, row));
            }
        }
        // Restore section boundaries between surviving root rows. Inside
        // a user folder the chosen order defines one continuous section.
        let mut rows = vec![];
        let mut previous = None;
        for (section, row) in place(tree, &mut slots, scope, projection, &mut Vec::new()) {
            if previous.replace(section) != Some(section) {
                separator(&mut rows);
            }
            rows.push(row);
        }
        rows
    }
}

type Slots = HashMap<String, Vec<(usize, Row)>>;

fn place(
    tree: &[MenuNode],
    slots: &mut Slots,
    scope: MenuScope,
    projection: &mut project::Projection,
    insertions: &mut Vec<(usize, String)>,
) -> Vec<(usize, Row)> {
    let mut rows = Vec::new();
    for node in tree {
        match node {
            MenuNode::Item(key) => {
                if let Some(items) = slots.remove(key) {
                    rows.extend(items);
                }
            }
            MenuNode::Child { key, parents } => {
                if projection.collect(scope, key, parents) {
                    insertions.push((rows.len(), key.clone()));
                }
            }
            MenuNode::Folder { name, children, .. } => {
                let mut pending = Vec::new();
                let children = place(children, slots, scope, projection, &mut pending);
                if !children.is_empty() || !pending.is_empty() {
                    let section = children.first().map_or(0, |(section, _)| *section);
                    let mut folder = group(
                        &name.replace('&', "&&"),
                        "\u{e8b7}",
                        children.into_iter().map(|(_, row)| row).collect(),
                    );
                    folder.folder = true;
                    projection.defer(&mut folder, pending);
                    rows.push((section, folder));
                }
            }
        }
    }
    rows
}
