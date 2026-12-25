//! Commands receive stable IDs. Insert positions are gaps in the original
//! (pre-drag) order; usize::MAX means append. Validate before mutating.
use super::*;

pub(super) const PANEL_MISSING: &str = "找不到收纳盒";
const TAB_MISSING: &str = "找不到标签页";
const LOCKED: &str = "请先解锁位置";
const FULL: &str = "收纳盒或标签页数量已达上限";
const POSITION: &str = "收纳盒位置或大小无效";

pub(super) fn title(name: &str) -> AppResult<&str> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_TAB_NAME_CHARS
        || name.contains(char::is_control)
    {
        return Err(format!(
            "名称应为 1 到 {MAX_TAB_NAME_CHARS} 个字符，不能包含控制字符"
        ));
    }
    Ok(name)
}

impl Panel {
    fn take(&mut self, index: usize) -> Tab {
        let tab = self.tabs.remove(index);
        if self.active == tab.id && !self.tabs.is_empty() {
            self.active = self.tabs[index.min(self.tabs.len() - 1)].id;
        }
        tab
    }

    pub(super) fn unlocked(&self) -> AppResult<()> {
        if self.locked {
            Err(LOCKED.into())
        } else {
            Ok(())
        }
    }
}

impl Workspace {
    pub(super) fn location(&self, tab: TabId) -> AppResult<(usize, usize)> {
        for (p, panel) in self.panels.iter().enumerate() {
            if let Some(i) = panel.tabs.iter().position(|t| t.id == tab) {
                return Ok((p, i));
            }
        }
        Err(TAB_MISSING.into())
    }

    fn index(&self, panel: PanelId) -> AppResult<usize> {
        self.panels
            .iter()
            .position(|p| p.id == panel)
            .ok_or_else(|| PANEL_MISSING.into())
    }

    /// Counts are additions: a new box needs both a panel and its first tab.
    pub fn has_room(&self, panels: usize, tabs: usize) -> bool {
        self.panels.len().saturating_add(panels) <= MAX_PANELS
            && self
                .panels
                .iter()
                .map(|p| p.tabs.len())
                .sum::<usize>()
                .saturating_add(tabs)
                <= MAX_TABS
    }

    fn allocate(&mut self, panels: usize, tabs: usize) -> AppResult<u64> {
        if !self.has_room(panels, tabs) {
            return Err(FULL.into());
        }
        self.last_id = self
            .last_id
            .max(self.display.reserved)
            .checked_add((panels + tabs) as u64)
            .ok_or(FULL)?;
        Ok(self.last_id)
    }

    pub fn create(
        &mut self,
        layout: Layout,
        name: &str,
        placement: Placement,
    ) -> AppResult<PanelId> {
        if !placement.valid() {
            return Err(POSITION.into());
        }
        let name = title(name)?.to_owned();
        let active = self.allocate(1, 1)?;
        let id = active - 1;
        self.panels.push(Panel {
            id,
            tabs: vec![Tab {
                id: active,
                name,
                sort: None,
                binding: 0,
                browse: Default::default(),
                widths: [0; 5],
                members: Vec::new(),
            }],
            active,
            anchor: self.display.edited(&placement),
            placement,
            style: Style::new(layout),
            locked: false,
            collapsed: false,
            alternate: None,
        });
        Ok(id)
    }

    pub fn add_tab(&mut self, panel: PanelId, name: &str) -> AppResult<TabId> {
        let p = self.index(panel)?;
        let name = title(name)?.to_owned();
        let id = self.allocate(0, 1)?;
        let panel = &mut self.panels[p];
        panel.tabs.push(Tab {
            id,
            name,
            sort: None,
            binding: 0,
            browse: Default::default(),
            widths: [0; 5],
            members: Vec::new(),
        });
        panel.active = id;
        Ok(id)
    }

    pub fn rename(&mut self, tab: TabId, name: &str) -> AppResult<()> {
        let (p, i) = self.location(tab)?;
        self.panels[p].tabs[i].name = title(name)?.to_owned();
        Ok(())
    }

    pub fn activate(&mut self, tab: TabId) -> AppResult<()> {
        let (p, _) = self.location(tab)?;
        self.panels[p].active = tab;
        Ok(())
    }

    pub fn raise(&mut self, panel: PanelId) -> AppResult<()> {
        let index = self.index(panel)?;
        self.panels[index..].rotate_left(1);
        Ok(())
    }

    pub fn place(&mut self, panel: PanelId, placement: Placement) -> AppResult<()> {
        let anchor = self.display.edited(&placement);
        let panel = self.panel_mut(panel).ok_or(PANEL_MISSING)?;
        panel.unlocked()?;
        if !placement.valid() {
            return Err(POSITION.into());
        }
        panel.anchor = anchor;
        panel.placement = placement;
        Ok(())
    }

    /// Switching between a box and a Dock swaps presentations, not contents.
    /// On the first switch copy the user's palette and animation preferences.
    pub fn convert(&mut self, panel: PanelId, layout: Layout) -> AppResult<()> {
        let panel = self.panel_mut(panel).ok_or(PANEL_MISSING)?;
        let dock = layout == Layout::Dock;
        if (panel.style.layout == Layout::Dock) != dock {
            panel.unlocked()?;
            let old = panel.style;
            let previous = (panel.placement.clone(), old, panel.anchor);
            (panel.placement, panel.style, panel.anchor) =
                panel.alternate.replace(previous).unwrap_or_else(|| {
                    let (width, height) = if dock {
                        placement::DOCK_LIMITS
                    } else {
                        (360, 260)
                    };
                    (
                        Placement {
                            width,
                            height,
                            ..panel.placement.clone()
                        },
                        Style {
                            material: old.material,
                            dark: old.dark,
                            tint: old.tint,
                            accent: old.accent,
                            transparency: old.transparency,
                            duration_ms: old.duration_ms,
                            delay_ms: old.delay_ms,
                            lens_radius: old.lens_radius,
                            lens_lift: old.lens_lift,
                            wheel_distance: old.wheel_distance,
                            scroll_ms: old.scroll_ms,
                            edge_speed: old.edge_speed,
                            hover_ms: old.hover_ms,
                            auto_collapse: old.auto_collapse,
                            ..Style::new(layout)
                        },
                        panel.anchor,
                    )
                });
        }
        panel.style.layout = layout;
        Ok(())
    }

    pub(crate) fn move_tab(&mut self, tab: TabId, panel: PanelId, at: usize) -> AppResult<()> {
        let (from, index) = self.location(tab)?;
        let to = self.index(panel)?;
        if from != to {
            self.panels[from].unlocked()?;
            self.panels[to].unlocked()?;
        }
        let at = if from == to && index < at { at - 1 } else { at };
        let moving = self.panels[from].take(index);
        let target = &mut self.panels[to];
        target.tabs.insert(at.min(target.tabs.len()), moving);
        target.active = tab;
        if self.panels[from].tabs.is_empty() {
            self.panels.remove(from);
        }
        Ok(())
    }

    pub fn merge(&mut self, source: PanelId, target: PanelId, at: usize) -> AppResult<()> {
        let from = self.index(source)?;
        let to = self.index(target)?;
        if from == to {
            return Ok(());
        }
        self.panels[from].unlocked()?;
        self.panels[to].unlocked()?;
        let source = self.panels.remove(from);
        let target = &mut self.panels[to - usize::from(from < to)];
        let gap = at.min(target.tabs.len());
        target.tabs.splice(gap..gap, source.tabs);
        target.active = source.active;
        Ok(())
    }

    /// Pulling out the last tab moves the existing panel without changing ID.
    pub fn detach(&mut self, tab: TabId, placement: Placement) -> AppResult<PanelId> {
        let (p, index) = self.location(tab)?;
        if !placement.valid() {
            return Err(POSITION.into());
        }
        self.panels[p].unlocked()?;
        if self.panels[p].tabs.len() == 1 {
            self.panels[p].anchor = self.display.edited(&placement);
            self.panels[p].placement = placement;
            return Ok(self.panels[p].id);
        }
        let id = self.allocate(1, 0)?;
        let source = &mut self.panels[p];
        let panel = Panel {
            id,
            tabs: vec![source.take(index)],
            active: tab,
            anchor: self.display.edited(&placement),
            placement,
            style: source.style,
            locked: false,
            collapsed: false,
            alternate: source.alternate.clone(),
        };
        self.panels.push(panel);
        Ok(id)
    }

    pub fn remove_tab(&mut self, tab: TabId) -> AppResult<()> {
        let (p, i) = self.location(tab)?;
        let removed = self.panels[p].take(i);
        if self.panels[p].tabs.is_empty() {
            self.panels.remove(p);
        }
        self.release(removed.members);
        Ok(())
    }

    pub fn dissolve(&mut self, panel: PanelId) -> AppResult<()> {
        let index = self.index(panel)?;
        let removed = self.panels.remove(index);
        self.release(removed.tabs.into_iter().flat_map(|t| t.members));
        Ok(())
    }
}
