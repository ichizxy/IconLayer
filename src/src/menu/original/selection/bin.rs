//! A skin may borrow the presentation of the bin command, never its offset.
use super::*;
use catalog::{EMPTY_BIN, EmptyBin};

const CHANGED: &str = "清空回收站菜单已改变";

#[derive(Clone)]
pub(super) struct Bin {
    source: u32,
    token: usize,
    tracked: Proof,
    mirror: Option<Proof>,
}

#[derive(Clone, Default)]
struct Proof {
    data: usize,
    peer: Option<(u32, &'static str)>,
}

fn slot(menu: HMENU) -> AppResult<MENUITEMINFOW> {
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_DATA | MIIM_FTYPE | MIIM_STATE,
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, EMPTY_BIN, false, &mut info) }.map_err(error)?;
    if info.fState.contains(MFS_DEFAULT) {
        return Err(CHANGED.into());
    }
    Ok(info)
}

impl Bin {
    pub(super) fn new(bin: &EmptyBin) -> Self {
        Self {
            source: bin.source,
            token: bin.token(),
            tracked: Proof::default(),
            mirror: None,
        }
    }

    pub(super) fn witness(
        &mut self,
        root: HMENU,
        tracked: HMENU,
        parent: HMENU,
        commands: &Commands,
    ) -> AppResult<()> {
        self.tracked = self.prove(root, tracked, commands)?;
        if tracked != parent {
            self.mirror = Some(self.prove(root, parent, commands)?);
        }
        Ok(())
    }

    fn prove(&self, root: HMENU, parent: HMENU, commands: &Commands) -> AppResult<Proof> {
        let item = slot(parent)?;
        let data = item.dwItemData;
        if parent == root || item.dwItemData == self.token {
            return Ok(Proof { data, peer: None });
        }
        // Owner-draw code may need dwItemData itself. A replacement popup
        // must then also carry an independently bound bin root verb. Never
        // infer identity from a localized caption or an isolated numeric ID.
        if !item.fType.contains(MFT_OWNERDRAW) {
            return Err(CHANGED.into());
        }
        let tree = Lineage::snapshot(parent)?;
        let peer = ["open", "properties"].into_iter().find_map(|name| {
            commands
                .iter()
                .filter_map(|(&id, command)| {
                    let (original, Binding::Shell { verb, .. }) = command.as_ref()? else {
                        return None;
                    };
                    let projected = tree.paths.get(&id)?.as_ref()?;
                    (original.parent == root
                        && verb.as_deref() == Some(name)
                        && projected.parent == parent)
                        .then_some((id, name))
                })
                .min()
        });
        peer.ok_or(CHANGED)?;
        Ok(Proof { data, peer })
    }

    pub(super) fn bound(&self, context: &IContextMenu) -> bool {
        catalog::verb(context, self.source - FIRST) == Some("empty") && self.peer_bound(context)
    }

    fn peer_bound(&self, context: &IContextMenu) -> bool {
        std::iter::once(&self.tracked)
            .chain(&self.mirror)
            .filter_map(|proof| proof.peer)
            .all(|(id, verb)| catalog::verb(context, id - FIRST) == Some(verb))
    }

    // Check the entire attached tree and the separately owned display, not
    // just the original root level. GetCommandString may itself pump messages.
    pub(super) fn check_aliases(
        context: &IContextMenu,
        count: u32,
        display: &Display,
    ) -> AppResult<()> {
        let offsets = || -> AppResult<_> {
            let mut offsets = std::collections::BTreeSet::new();
            let mirror = (display.parent != display.shown.parent).then_some(display.parent);
            for menu in std::iter::once(display.root).chain(mirror) {
                if unsafe { IsMenu(menu) }.as_bool() {
                    offsets.extend(
                        layout::ids(menu)?
                            .into_iter()
                            .filter_map(|id| id.checked_sub(FIRST))
                            .filter(|&offset| offset < count),
                    );
                }
            }
            Ok(offsets)
        };
        let before = offsets()?;
        if before
            .iter()
            .any(|&offset| catalog::verb(context, offset) == Some("empty"))
            || offsets()? != before
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    // Lineage has already proved uniqueness, enabled ancestors and leaf
    // identity. Both the tracked tree and any live mirror can still revoke.
    pub(super) fn check(&self, root: HMENU, display: &Display) -> AppResult<()> {
        let check = |tree: HMENU, parent: HMENU, proof: &Proof| -> AppResult<()> {
            let item = slot(parent)?;
            if layout::ids(tree)?.contains(&self.source) {
                return Err(CHANGED.into());
            }
            if item.dwItemData != self.token {
                if !item.fType.contains(MFT_OWNERDRAW) || item.dwItemData != proof.data {
                    return Err(CHANGED.into());
                }
                if parent != root && !layout::root_leaf(parent, proof.peer.ok_or(CHANGED)?.0)? {
                    return Err(CHANGED.into());
                }
            }
            Ok(())
        };
        if unsafe { IsMenu(root) }.as_bool() {
            check(root, display.shown.parent, &self.tracked)?;
        }
        if let Some(mirror) = &self.mirror
            && unsafe { IsMenu(display.parent) }.as_bool()
        {
            check(display.parent, display.parent, mirror)?;
        }
        Ok(())
    }

    pub(super) fn resolve(&self, native: &Native, display: &Display) -> AppResult<()> {
        let bin = EmptyBin::binding(native)?;
        if bin.source != self.source
            || bin.token() != self.token
            || !self.peer_bound(&native.context)
        {
            return Err(CHANGED.into());
        }
        let root = display.root;
        if !display.closed && (display.parent != root || slot(root)?.fType.contains(MFT_OWNERDRAW))
        {
            return Err(CHANGED.into());
        }
        if unsafe { IsMenu(root) }.as_bool()
            && display.shown.parent == root
            && !slot(root)?.fType.contains(MFT_OWNERDRAW)
        {
            EmptyBin::verify(native)?;
        }
        Self::check_aliases(&native.context, native.count, display)
    }
}
