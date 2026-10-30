use super::*;

pub struct Members {
    pub items: BTreeMap<String, [i32; 2]>,
    observed: BTreeMap<String, [i32; 2]>,
    pub committed: RECT,
    pub changes: u32,
}

impl Members {
    pub fn new(paths: &[String], observed: BTreeMap<String, [i32; 2]>, rect: RECT) -> Self {
        Self {
            items: paths
                .iter()
                .take(2)
                .filter_map(|p| observed.get(p).map(|xy| (p.clone(), *xy)))
                .collect(),
            observed,
            committed: rect,
            changes: 0,
        }
    }

    pub fn refresh(&mut self, native: &Native, frame: &window::Frame) -> Result<()> {
        let now = native.positions()?;
        let a = native.to_list(POINT {
            x: self.committed.left + 3,
            y: self.committed.top + 34,
        })?;
        let b = native.to_list(POINT {
            x: self.committed.right - 3,
            y: self.committed.bottom - 3,
        })?;
        let inside = |p: &[i32; 2]| {
            let x = p[0] + native.spacing.x / 2;
            let y = p[1] + native.spacing.y / 2;
            x >= a.x && x < b.x && y >= a.y && y < b.y
        };
        let previous = self.items.clone();
        self.items.retain(|name, xy| {
            if let Some(p) = now.get(name).filter(|p| inside(p)) {
                *xy = *p;
                true
            } else {
                false
            }
        });
        for (name, p) in &now {
            // Only an actual item move/addition enrolls a new member. Moving a
            // fence over untouched desktop items must never capture them.
            if inside(p) && self.observed.get(name) != Some(p) {
                self.items.insert(name.clone(), *p);
            }
        }
        if previous.keys().ne(self.items.keys()) {
            self.changes += 1;
        }
        native.allow_members(self.items.keys());
        self.observed = now;
        frame.set_count(self.items.len());
        Ok(())
    }

    pub fn commit(&mut self, native: &Native, frame: &window::Frame, rect: RECT) -> Result<bool> {
        self.refresh(native, frame)?;
        let accepted = self.follow(native, rect)?;
        frame.apply(self.committed)?;
        frame.state.desired.set(self.committed);
        Ok(accepted)
    }

    // Called while the title is held. Membership and collision data were read
    // once at drag start; this path never enumerates or resolves Shell items.
    pub fn follow(&mut self, native: &Native, rect: RECT) -> Result<bool> {
        let dx = rect.left - self.committed.left;
        let dy = rect.top - self.committed.top;
        let target: Vec<_> = self
            .items
            .iter()
            .map(|(name, xy)| {
                (
                    name.clone(),
                    POINT {
                        x: xy[0] + dx,
                        y: xy[1] + dy,
                    },
                )
            })
            .collect();
        let clear = target.iter().all(|(_, p)| {
            self.observed.iter().all(|(name, xy)| {
                self.items.contains_key(name)
                    || (p.x - xy[0]).abs() >= native.spacing.x.max(1)
                    || (p.y - xy[1]).abs() >= native.spacing.y.max(1)
            })
        });
        if !clear {
            return Ok(false);
        }
        if dx != 0 || dy != 0 {
            native.position(&target)?;
        }
        for (name, p) in &target {
            self.observed.insert(name.clone(), [p.x, p.y]);
            self.items.insert(name.clone(), [p.x, p.y]);
        }
        self.committed = rect;
        Ok(true)
    }
}

pub fn check(
    native: &Native,
    frame: &window::Frame,
    paths: &[String],
    home: RECT,
) -> Result<serde_json::Value> {
    let initial = native.positions()?;
    let mut members = Members::new(paths, initial.clone(), home);
    let a = initial[&paths[0]];
    let c = initial[&paths[2]];
    let outside = POINT {
        x: c[0] + native.spacing.x,
        y: c[1],
    };
    native.position(&[(paths[0].clone(), outside)])?;
    members.refresh(native, frame)?;
    let removed = !members.items.contains_key(&paths[0]);
    native.position(&[(paths[2].clone(), POINT { x: a[0], y: a[1] })])?;
    members.refresh(native, frame)?;
    let added = members.items.contains_key(&paths[2]);
    let moved = RECT {
        left: home.left + native.spacing.x,
        right: home.right + native.spacing.x,
        top: home.top + native.spacing.y,
        bottom: home.bottom + native.spacing.y,
    };
    let committed = members.commit(native, frame, moved)?;
    let actual = native.positions()?;
    let detached_stays = actual.get(&paths[0]) == Some(&[outside.x, outside.y]);
    let joined_follows =
        actual.get(&paths[2]) == Some(&[a[0] + native.spacing.x, a[1] + native.spacing.y]);
    // Exercise live updates before any release/commit. Repeated grid moves
    // reuse PIDLs and membership, including a detached item that must stay put.
    let mut live_checks = Vec::new();
    let mut max_live_us = 0;
    for rect in [home, moved, home, moved] {
        let start = Instant::now();
        let accepted = members.follow(native, rect)?;
        max_live_us = max_live_us.max(start.elapsed().as_micros());
        let current = native.positions()?;
        let expected = [a[0] + rect.left - home.left, a[1] + rect.top - home.top];
        live_checks.push(
            accepted
                && current.get(&paths[2]) == Some(&expected)
                && current.get(&paths[0]) == Some(&[outside.x, outside.y]),
        );
    }
    let live_passed = live_checks.iter().all(|passed| *passed);
    members.commit(native, frame, home)?;
    native.position(&[
        (paths[2].clone(), POINT { x: c[0], y: c[1] }),
        (paths[0].clone(), POINT { x: a[0], y: a[1] }),
    ])?;
    members.refresh(native, frame)?;
    let restored = native.positions()? == initial && members.items.len() == 2;
    let free_target = POINT {
        x: a[0] + 17,
        y: a[1] + 23,
    };
    let accepted = native.probe_free_position(&paths[0], free_target)?;
    let immediate = native.positions()?;
    host::pump(350);
    let delayed = native.positions()?;
    let others_unchanged = initial
        .iter()
        .filter(|(p, _)| *p != &paths[0])
        .all(|(p, xy)| delayed.get(p) == Some(xy));
    let flags_unchanged = unsafe { native.view.GetCurrentFolderFlags()? } == native.flags;
    native.position(&[(paths[0].clone(), POINT { x: a[0], y: a[1] })])?;
    let free_restored = native.positions()? == initial;
    Ok(
        serde_json::json!({"drag_out_removes":removed,"drag_in_adds":added,"commit_succeeded":committed,
        "detached_item_stays":detached_stays,"joined_item_follows":joined_follows,"restored":restored,
        "live_follow_before_release":live_passed,"live_follow_checks":live_checks,"max_live_update_us":max_live_us,
        "free_position_probe":{"message_accepted":accepted,"requested":[free_target.x,free_target.y],"immediate":immediate.get(&paths[0]),"after_350ms":delayed.get(&paths[0]),
            "exact":delayed.get(&paths[0])==Some(&[free_target.x,free_target.y]),"outside_unchanged":others_unchanged,"flags_unchanged":flags_unchanged,"restored":free_restored},
        "passed":removed && added && committed && detached_stays && joined_follows && live_passed && restored && others_unchanged && flags_unchanged && free_restored,
        "method":"actual Explorer item positions through COM; not physical mouse gestures"}),
    )
}
