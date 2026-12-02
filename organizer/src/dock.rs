//! A container has one identity, ordered display tiles, one saved box rectangle
//! and two presentations. A tile may be both a member and an explicit pin;
//! neither changing presentation nor editing a pin transfers ownership.
use super::*;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DockEdge {
    Left,
    Top,
    Right,
    #[default]
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DockSettings {
    pub edge: DockEdge,
    pub auto_hide: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerForm {
    #[default]
    Box,
    Dock,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ContainerTile {
    Item {
        item: ItemId,
        #[serde(default)]
        pinned: bool,
    },
    Separator {
        id: u64,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TileKey {
    Item { item: ItemId },
    Separator { id: u64 },
}

impl ContainerTile {
    pub fn key(&self) -> TileKey {
        match self {
            Self::Item { item, .. } => TileKey::Item { item: item.clone() },
            Self::Separator { id } => TileKey::Separator { id: *id },
        }
    }

    pub fn item(&self) -> Option<&ItemId> {
        match self {
            Self::Item { item, .. } => Some(item),
            Self::Separator { .. } => None,
        }
    }
}

impl BoxView {
    pub fn visible_tiles(&self) -> impl Iterator<Item = &ContainerTile> + '_ {
        self.tiles.iter().filter(|tile| {
            self.form == ContainerForm::Box
                || tile
                    .item()
                    .is_none_or(|id| !self.hidden_in_dock.contains(id))
        })
    }

    pub(super) fn migrate_tiles(&mut self) {
        if self.tiles.is_empty() {
            self.tiles.extend(
                self.members
                    .iter()
                    .cloned()
                    .map(|item| ContainerTile::Item {
                        item,
                        pinned: false,
                    }),
            );
        }
    }

    pub(super) fn tiles_valid(&self) -> bool {
        let mut keys = BTreeSet::new();
        let mut members = self.members.iter();
        for tile in &self.tiles {
            if !keys.insert(tile.key()) {
                return false;
            }
            match tile {
                ContainerTile::Item { item, pinned } => {
                    if item.as_str().is_empty() || (self.hidden_in_dock.contains(item) && *pinned) {
                        return false;
                    }
                    if self.members.contains(item) {
                        if members.next() != Some(item) {
                            return false;
                        }
                    } else if !pinned {
                        return false;
                    }
                }
                ContainerTile::Separator { id: 0 } => return false,
                ContainerTile::Separator { .. } => {}
            }
        }
        members.next().is_none()
            && self
                .hidden_in_dock
                .iter()
                .all(|id| self.members.contains(id))
    }

    pub(super) fn remove_members(&mut self, mut remove: impl FnMut(&ItemId) -> bool) {
        self.members.retain(|id| {
            if !remove(id) {
                return true;
            }
            self.hidden_in_dock.remove(id);
            self.tiles.retain(
                |tile| !matches!(tile, ContainerTile::Item {item, pinned: false} if item == id),
            );
            false
        });
    }

    pub(super) fn move_members_here(
        &mut self,
        items: impl IntoIterator<Item = ItemId>,
        before: Option<&TileKey>,
    ) {
        let mut moving = Vec::new();
        for item in items {
            let tile = self
                .tiles
                .iter()
                .position(|tile| tile.item() == Some(&item))
                .map(|index| self.tiles.remove(index))
                .unwrap_or_else(|| ContainerTile::Item {
                    item: item.clone(),
                    pinned: false,
                });
            if !self.members.contains(&item) {
                self.members.push(item);
            }
            moving.push(tile);
        }
        let index = before
            .and_then(|key| self.index(key).ok())
            .unwrap_or(self.tiles.len());
        self.tiles.splice(index..index, moving);
        self.sync_member_order();
    }

    fn sync_member_order(&mut self) {
        let members: BTreeSet<_> = self.members.iter().collect();
        self.members = self
            .tiles
            .iter()
            .filter_map(ContainerTile::item)
            .filter(|item| members.contains(item))
            .cloned()
            .collect();
    }

    pub(super) fn pin(
        &mut self,
        items: Vec<ItemId>,
        before: Option<TileKey>,
    ) -> Result<(), ModelError> {
        if let Some(key) = &before {
            self.index(key)?;
            if matches!(key, TileKey::Item {item} if items.contains(item)) {
                return Err(ModelError::InvalidPlacement);
            }
        }
        let mut added = Vec::new();
        for item in items {
            self.hidden_in_dock.remove(&item);
            let existing = self
                .tiles
                .iter()
                .position(|tile| tile.item() == Some(&item));
            if let Some(index) = existing {
                if before.is_none() {
                    // Pinning an existing tile never silently reorders it.
                    self.tiles[index] = ContainerTile::Item { item, pinned: true };
                    continue;
                }
                self.tiles.remove(index);
            }
            added.push(ContainerTile::Item { item, pinned: true });
        }
        let index = before
            .as_ref()
            .map_or(Ok(self.tiles.len()), |key| self.index(key))?;
        self.tiles.splice(index..index, added);
        self.sync_member_order();
        Ok(())
    }

    pub(super) fn unpin(&mut self, item: &ItemId) {
        let Some(index) = self.tiles.iter().position(|tile| tile.item() == Some(item)) else {
            return;
        };
        if self.members.contains(item) {
            self.tiles[index] = ContainerTile::Item {
                item: item.clone(),
                pinned: false,
            };
            if self.form == ContainerForm::Dock {
                self.hidden_in_dock.insert(item.clone());
            }
        } else {
            self.tiles.remove(index);
        }
    }

    pub(super) fn index(&self, key: &TileKey) -> Result<usize, ModelError> {
        self.tiles
            .iter()
            .position(|tile| &tile.key() == key)
            .ok_or(ModelError::InvalidPlacement)
    }

    pub(super) fn add_separator(
        &mut self,
        id: u64,
        before: Option<TileKey>,
    ) -> Result<(), ModelError> {
        let index = before
            .as_ref()
            .map_or(Ok(self.tiles.len()), |key| self.index(key))?;
        self.tiles.insert(index, ContainerTile::Separator { id });
        Ok(())
    }

    pub(super) fn remove_separator(&mut self, id: u64) {
        self.tiles.retain(
            |tile| !matches!(tile, ContainerTile::Separator {id: tile_id} if *tile_id == id),
        );
    }

    pub(super) fn move_tile(
        &mut self,
        key: TileKey,
        before: Option<TileKey>,
    ) -> Result<(), ModelError> {
        let index = self.index(&key)?;
        if before.as_ref() == Some(&key) {
            return Ok(());
        }
        if let Some(before) = &before {
            self.index(before)?;
        }
        let tile = self.tiles.remove(index);
        let index = before
            .as_ref()
            .map_or(Ok(self.tiles.len()), |key| self.index(key))?;
        self.tiles.insert(index, tile);
        self.sync_member_order();
        Ok(())
    }

    pub(super) fn uses_tile(&self, lookup: &ItemId) -> bool {
        self.tiles.iter().any(|tile| tile.item() == Some(lookup))
    }

    pub(super) fn has_pin(&self, lookup: &ItemId) -> bool {
        self.tiles.iter().any(
            |tile| matches!(tile, ContainerTile::Item { item, pinned: true } if item == lookup),
        )
    }

    pub(super) fn purge_tile(&mut self, item: &ItemId) {
        self.members.retain(|member| member != item);
        self.hidden_in_dock.remove(item);
        self.tiles.retain(|tile| tile.item() != Some(item));
    }

    pub(super) fn rekey_tiles(&mut self, old: &ItemId, new: &ItemId) {
        if self.hidden_in_dock.remove(old) {
            self.hidden_in_dock.insert(new.clone());
        }
        for tile in &mut self.tiles {
            if let ContainerTile::Item { item, .. } = tile
                && item == old
            {
                *item = new.clone();
            }
        }
    }
}
