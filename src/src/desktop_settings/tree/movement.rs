//! One set of placement rules for the move picker, shortcuts and pointer.
use super::{Kind, Tree};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    Out,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target<'a> {
    Root,
    Origin,
    Folder { label: &'a str, depth: usize },
}

/// A location in the current projection. A leaf with no destination folder
/// goes back to its provider; it is never inserted at the menu root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Destination {
    pub parent: Option<usize>,
    pub before: Option<usize>,
}

impl Destination {
    fn end(parent: Option<usize>) -> Self {
        Self {
            parent,
            before: None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct MovePlan {
    pub source: String,
    pub leaf: bool,
    pub parent: Option<String>,
    pub before: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropMark {
    Into,
    Before,
    After,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropSite {
    pub dest: Destination,
    pub row: usize,
    pub mark: DropMark,
}

impl Tree {
    fn descendant(&self, mut child: Option<usize>, ancestor: usize) -> bool {
        while let Some(i) = child {
            if i == ancestor {
                return true;
            }
            child = self.rows[i].parent;
        }
        false
    }

    fn next(&self, i: usize) -> Option<usize> {
        (i + 1..self.rows.len())
            .find(|&j| self.rows[j].parent == self.rows[i].parent && !self.rows[j].kind.native())
    }

    pub fn step(&self, i: usize, step: Step) -> Option<Destination> {
        let row = self.rows.get(i)?;
        if row.kind.native() {
            return None;
        }
        let parent = row.parent;
        Some(match step {
            Step::Up => {
                let previous = (0..i)
                    .rev()
                    .find(|&j| self.rows[j].parent == parent && !self.rows[j].kind.native())?;
                Destination {
                    parent,
                    before: Some(previous),
                }
            }
            Step::Down => Destination {
                parent,
                before: self.next(self.next(i)?),
            },
            Step::Out => {
                let folder = parent?;
                let outer = self.rows[folder].parent;
                if row.kind == Kind::Collected && outer.is_none() {
                    Destination::end(None)
                } else {
                    Destination {
                        parent: outer,
                        before: self.next(folder),
                    }
                }
            }
        })
    }

    /// Keep the current folder in the list, disabled. A filtered-out folder
    /// is still a destination; neither the source nor its subtree is one.
    pub fn destinations(
        &self,
        i: usize,
    ) -> impl Iterator<Item = (Target<'_>, Option<Destination>)> {
        let source = self.rows.get(i).filter(|r| !r.kind.fixed());
        let root = source.map(|row| {
            let (target, enabled) = if row.kind.leaf() {
                (Target::Origin, row.kind == Kind::Collected)
            } else {
                (Target::Root, row.parent.is_some())
            };
            (target, enabled.then_some(Destination::end(None)))
        });
        let folders = self.rows.iter().enumerate().filter_map(move |(j, row)| {
            let source = source?;
            if row.kind != Kind::Folder || self.descendant(Some(j), i) {
                return None;
            }
            let depth = std::iter::successors(row.parent, |&p| self.rows[p].parent).count();
            let dest = (source.parent != Some(j)).then_some(Destination::end(Some(j)));
            Some((
                Target::Folder {
                    label: &row.label,
                    depth,
                },
                dest,
            ))
        });
        root.into_iter().chain(folders)
    }

    pub fn can_choose_destination(&self, i: usize) -> bool {
        self.destinations(i).any(|(_, dest)| dest.is_some())
    }

    /// Resolve indices once, before applying the edit to a draft. Reject
    /// cycles, native placements and drops that would only redraw the tree.
    pub fn plan_move(&self, i: usize, dest: Destination) -> Option<MovePlan> {
        let row = self.rows.get(i)?;
        if row.kind.fixed()
            || (row.kind == Kind::NativeLeaf && dest.parent.is_none())
            || dest.before == Some(i)
            || dest
                .parent
                .is_some_and(|p| self.rows.get(p).is_none_or(|r| r.kind != Kind::Folder))
            || dest.before.is_some_and(|b| {
                self.rows
                    .get(b)
                    .is_none_or(|r| r.parent != dest.parent || r.kind.native())
            })
            || self.descendant(dest.parent, i)
            || (row.parent == dest.parent && dest.before == self.next(i))
        {
            return None;
        }
        let key = |j: usize| self.rows[j].key.clone();
        Some(MovePlan {
            source: row.key.clone(),
            leaf: row.kind.leaf(),
            parent: dest.parent.map(key),
            before: dest.before.map(key),
        })
    }

    pub fn drop_on(&self, source: usize, i: usize, y: i32, bounds: Range<i32>) -> Option<DropSite> {
        let from = self.rows.get(source)?;
        let row = self.rows.get(i)?;
        if from.kind.fixed() || !row.displayed || self.descendant(Some(i), source) {
            return None;
        }
        let into = |parent| DropSite {
            dest: Destination::end(parent),
            row: i,
            mark: DropMark::Into,
        };
        // The exact provider parent is a valid return target even when its
        // own position is fixed or its name coincides with another branch.
        if from.origin.as_ref() == Some(&row.key) {
            return Some(into(None));
        }
        if row.kind.native() {
            return None;
        }
        let top = i64::from(bounds.start);
        let bottom = i64::from(bounds.end);
        let y = i64::from(y);
        let margin = (bottom - top) / 4;
        if row.kind == Kind::Folder && (top + margin..bottom - margin).contains(&y) {
            return Some(into(Some(i)));
        }
        if from.kind.leaf() && row.parent.is_none() {
            return None;
        }
        let after = y >= (top + bottom) / 2;
        let before = if after { self.next(i) } else { Some(i) };
        Some(DropSite {
            dest: Destination {
                parent: row.parent,
                before,
            },
            row: i,
            mark: if after {
                DropMark::After
            } else {
                DropMark::Before
            },
        })
    }

    /// When the hit test finds blank space, the host checks this row's
    /// measured bottom before allowing insertion at the end of the root.
    pub fn drop_at_end(&self, source: usize) -> Option<DropSite> {
        let kind = self.rows.get(source)?.kind;
        if kind.fixed() || kind.leaf() {
            return None;
        }
        let row = self
            .rows
            .iter()
            .rposition(|r| r.displayed && r.parent.is_none() && !r.kind.native())?;
        Some(DropSite {
            dest: Destination::end(None),
            row,
            mark: DropMark::After,
        })
    }
}
