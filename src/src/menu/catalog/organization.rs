//! Reorder presentation rows, not Shell menu slots. The original projection
//! retains every proof, lazy parent and bitmap for the whole session.
use super::*;
use crate::pixels::Dib;
use crate::settings::{self, MenuNode, MenuScope};
use std::collections::{HashMap, HashSet};

use desktop_settings::{MenuIcon, UserAction};

// Both presenters borrow the same session-local, premultiplied bitmap.
#[derive(Default)]
pub(super) struct Icons(Vec<(MenuIcon, Dib)>);

impl Icons {
    pub(super) fn style(
        &mut self,
        owner: HWND,
        scope: MenuScope,
        key: &str,
        row: &mut Row,
        default: Option<MenuIcon>,
    ) {
        let (name, icon) = settings::menu_style(scope, key);
        if let Some(name) = name {
            let mut label = name.replace('&', "&&");
            if let Some((_, suffix)) = row.label.split_once('\t') {
                label.push('\t');
                label.push_str(suffix);
            }
            row.label = label;
        }
        let Some(icon) = icon.or(default) else { return };
        row.icon = match icon {
            MenuIcon::Star => "\u{e735}",
            MenuIcon::Tool => "\u{e90f}",
            MenuIcon::Folder => "\u{e8b7}",
        }
        .into();
        if let Some((_, dib)) = self.0.iter().find(|(kind, _)| *kind == icon) {
            row.bitmap = dib.bitmap;
        } else if let Some(mut dib) = bitmap(owner, icon, &row.icon) {
            row.bitmap = dib.unselect();
            self.0.push((icon, dib));
        }
    }
}

fn bitmap(owner: HWND, icon: MenuIcon, glyph: &str) -> Option<Dib> {
    use windows::{Win32::Graphics::Gdi::*, core::w};
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(owner) }.max(96);
    let edge = (16 * dpi as i32 + 48) / 96;
    let mut dib = Dib::new(edge, edge).ok()?;
    unsafe {
        if icon == MenuIcon::Folder {
            let mut stock = SHSTOCKICONINFO {
                cbSize: size_of::<SHSTOCKICONINFO>() as u32,
                ..Default::default()
            };
            SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICON | SHGSI_SMALLICON, &mut stock).ok()?;
            let drawn = DrawIconEx(dib.dc, 0, 0, stock.hIcon, edge, edge, 0, None, DI_NORMAL);
            let _ = DestroyIcon(stock.hIcon);
            drawn.ok()?;
        } else {
            let font = CreateFontW(
                -edge,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                w!("Segoe MDL2 Assets"),
            );
            if font.is_invalid() {
                return None;
            }
            let old = SelectObject(dib.dc, font.into());
            SetTextColor(dib.dc, COLORREF(0xffffff));
            SetBkColor(dib.dc, COLORREF(0));
            let mut rect = RECT {
                right: edge,
                bottom: edge,
                ..Default::default()
            };
            DrawTextW(
                dib.dc,
                &mut glyph.encode_utf16().collect::<Vec<_>>(),
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            SelectObject(dib.dc, old);
            let _ = DeleteObject(font.into());
            let color = if icon == MenuIcon::Star {
                0xffffaf1e
            } else {
                0xff3386d4
            };
            for pixel in dib.pixels() {
                *pixel = crate::pixels::fade(color, *pixel & 255);
            }
        }
    }
    Some(dib)
}

pub(super) fn clean(rows: &mut Vec<Row>) {
    let mut separator = true;
    rows.retain(|row| !(std::mem::replace(&mut separator, row.separator()) && row.separator()));
    if separator {
        rows.pop();
    }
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
        catalog: &mut Catalog,
        owner: HWND,
        live: bool,
    ) -> Vec<Row> {
        if self.0.last().is_some_and(|(_, r)| r.separator()) {
            self.0.pop();
        }
        if root {
            for (key, row) in &mut self.0 {
                if !key.is_empty() {
                    catalog.projection.icons.style(owner, scope, key, row, None);
                }
            }
            if settings::organized(scope) {
                let mut seen = HashSet::new();
                let keys = self
                    .0
                    .iter()
                    .filter(|(k, _)| !k.is_empty() && seen.insert(k))
                    .map(|(k, _)| k.clone())
                    .collect::<Vec<_>>();
                if let Some(tree) = settings::arrangement(scope, &keys) {
                    let mut layout = Layout {
                        scope,
                        catalog,
                        owner,
                        live,
                        slots: HashMap::new(),
                    };
                    let mut fixed = Vec::new();
                    let mut section = 0;
                    let mut index = 0;
                    for (key, row) in self.0 {
                        if row.separator() {
                            section += 1;
                            continue;
                        }
                        if key.is_empty() {
                            fixed.push((index, (Some(section), row)));
                        } else {
                            layout
                                .slots
                                .entry(key)
                                .or_default()
                                .push((Some(section), row));
                        }
                        index += 1;
                    }
                    let mut result = layout.place(&tree, &mut Vec::new());
                    for (index, item) in fixed {
                        result.insert(index.min(result.len()), item);
                    }
                    let mut rows = Vec::new();
                    let mut previous = None;
                    for (section, row) in result {
                        if section.is_some() && previous.is_some() && section != previous {
                            separator(&mut rows);
                        }
                        previous = section;
                        rows.push(row);
                    }
                    clean(&mut rows);
                    return rows;
                }
            }
        }
        self.0.into_iter().map(|(_, r)| r).collect()
    }
}

type Slot = (Option<usize>, Row);
struct Layout<'a> {
    scope: MenuScope,
    catalog: &'a mut Catalog,
    owner: HWND,
    live: bool,
    slots: HashMap<String, Vec<Slot>>,
}
impl Layout<'_> {
    fn place(&mut self, tree: &[MenuNode], insertions: &mut Vec<(usize, String)>) -> Vec<Slot> {
        let mut rows = Vec::new();
        let scope = self.scope;
        for node in tree {
            match node {
                MenuNode::Item(key) => {
                    if let Some(items) = self.slots.remove(key) {
                        rows.extend(items);
                    } else if let Some(action) = settings::user_action(scope, key) {
                        if action == UserAction::Separator {
                            rows.push((None, Row::default()));
                            continue;
                        }
                        let icon = if matches!(action, UserAction::Folder(_)) {
                            MenuIcon::Folder
                        } else {
                            MenuIcon::Tool
                        };
                        let index = self.catalog.projection.users.len();
                        self.catalog.projection.users.push(action);
                        let mut row = self.catalog.row("", "", Choice::User(index));
                        row.enabled = self.live;
                        self.catalog.projection.icons.style(
                            self.owner,
                            scope,
                            key,
                            &mut row,
                            Some(icon),
                        );
                        rows.push((None, row));
                    }
                }
                MenuNode::Child { key, parents } => {
                    if self.catalog.projection.collect(scope, key, parents) {
                        insertions.push((rows.len(), key.clone()));
                    }
                }
                MenuNode::Folder {
                    key,
                    name,
                    children,
                } => {
                    let mut pending = Vec::new();
                    let children = self.place(children, &mut pending);
                    let section = children.iter().find_map(|(section, _)| *section);
                    let mut folder = group(
                        &name.replace('&', "&&"),
                        "",
                        children.into_iter().map(|(_, row)| row).collect(),
                    );
                    folder.folder = true;
                    self.catalog.projection.defer(&mut folder, pending);
                    clean(&mut folder.children);
                    if folder.submenu() {
                        self.catalog.projection.icons.style(
                            self.owner,
                            scope,
                            key,
                            &mut folder,
                            Some(MenuIcon::Folder),
                        );
                        rows.push((section, folder));
                    }
                }
            }
        }
        rows
    }
}
