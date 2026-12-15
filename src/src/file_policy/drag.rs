//! An offer is valid for one hover or release only. The host re-hits and
//! revalidates the data, bindings and session before executing any choice.
mod focus;
pub use focus::{Focus, Recipient};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub copy: bool,
    pub move_items: bool,
    pub link: bool,
}

impl Effects {
    pub const NONE: Self = Self {
        copy: false,
        move_items: false,
        link: false,
    };
    pub const COPY: Self = Self {
        copy: true,
        ..Self::NONE
    };
    pub const MOVE: Self = Self {
        move_items: true,
        ..Self::NONE
    };
    pub const LINK: Self = Self {
        link: true,
        ..Self::NONE
    };
    pub const ALL: Self = Self {
        copy: true,
        move_items: true,
        link: true,
    };

    fn intersect(self, other: Self) -> Self {
        Self {
            copy: self.copy && other.copy,
            move_items: self.move_items && other.move_items,
            link: self.link && other.link,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blank {
    Arrange,
    Copy,
    Link,
}

impl Modifiers {
    fn intent(self) -> Blank {
        if self.alt || self.control && self.shift {
            Blank::Link
        } else if self.control {
            Blank::Copy
        } else {
            Blank::Arrange
        }
    }
}

/// Keep the selection-wide creation probe off the ordinary move path.
pub trait LayoutAccess {
    fn can_arrange(&self) -> bool;
    fn can_create(&self) -> bool;
}

#[derive(Clone, Copy, Debug)]
pub struct Drag {
    pub internal: bool,
    pub right: bool,
    pub allowed: Effects,
}

#[derive(Clone, Copy, Debug)]
pub struct Offer {
    drag: Drag,
    keys: Modifiers,
    files: bool,
    pub allowed: Effects,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recycle {
    pub permanent: bool,
    pub report: Effects,
}

impl Drag {
    /// Intersect with the original offer, not the last hover's answer.
    pub fn offer(self, keys: Modifiers, event: Effects, source: Effects) -> Offer {
        Offer {
            drag: self,
            keys,
            files: source == Effects::ALL,
            allowed: self.allowed.intersect(event).intersect(source),
        }
    }
}

impl Offer {
    pub fn accepts(self, previous: Modifiers, effect: Effects) -> bool {
        self.keys == previous && self.allowed.intersect(effect) != Effects::NONE
    }

    // Namespace icons advertise LINK even for a local layout move. This
    // handshake never authorizes creating a shortcut.
    fn layout(self) -> Effects {
        self.allowed.intersect(if self.files {
            Effects::MOVE
        } else {
            Effects::LINK
        })
    }

    /// Shelves are layout-only, independent of modifiers and auto-arrange.
    pub fn shelf(self) -> Effects {
        if self.drag.internal {
            self.layout()
        } else {
            Effects::NONE
        }
    }

    /// Re-probe the exact command after the menu closes. Left drags may
    /// never substitute a different command for the requested one.
    pub fn effect(self, action: Blank, access: &(impl LayoutAccess + ?Sized)) -> Effects {
        if !self.drag.internal || !self.drag.right && action != self.keys.intent() {
            return Effects::NONE;
        }
        match action {
            Blank::Arrange if access.can_arrange() => self.layout(),
            Blank::Copy if self.files && access.can_create() => {
                self.allowed.intersect(Effects::COPY)
            }
            Blank::Link if self.files && access.can_create() => {
                self.allowed.intersect(Effects::LINK)
            }
            _ => Effects::NONE,
        }
    }

    pub fn desktop(self, access: &(impl LayoutAccess + ?Sized)) -> Option<(Blank, Effects)> {
        for action in [self.keys.intent(), Blank::Copy, Blank::Link, Blank::Arrange] {
            let effect = self.effect(action, access);
            if effect != Effects::NONE {
                return Some((action, effect));
            }
            if !self.drag.right {
                break;
            }
        }
        None
    }

    /// The menu's stable display order differs from hover preference.
    pub fn menu(self, access: &(impl LayoutAccess + ?Sized)) -> impl Iterator<Item = Blank> {
        [Blank::Arrange, Blank::Copy, Blank::Link]
            .into_iter()
            .filter(move |&action| self.drag.right && self.effect(action, access) != Effects::NONE)
    }

    pub fn native(
        self,
        bin: bool,
        external_bound: bool,
        hover: impl FnOnce(Effects) -> Effects,
        can_recycle: impl FnOnce(bool) -> bool,
    ) -> Effects {
        // A bin handler could signal deletion back to an external source.
        // Negotiate locally and never pass that object to the handler.
        let effect = if bin && !self.drag.internal {
            Effects::MOVE
        } else {
            hover(self.allowed)
        };
        let effect = self.allowed.intersect(effect);
        if bin && self.recycle(effect, external_bound, can_recycle).is_none() {
            return Effects::NONE;
        }
        effect
    }

    pub fn recycle(
        self,
        effect: Effects,
        external_bound: bool,
        can_recycle: impl FnOnce(bool) -> bool,
    ) -> Option<Recycle> {
        if effect != Effects::MOVE
            || !self.allowed.move_items
            || self.keys.control
            || self.keys.alt
            || !self.drag.internal && (!external_bound || self.keys.shift)
            || !can_recycle(self.keys.shift)
        {
            return None;
        }
        Some(Recycle {
            permanent: self.keys.shift,
            // The guarded backend already did all work. Reporting MOVE
            // could authorize an external source to delete a replacement.
            report: if self.drag.internal {
                Effects::MOVE
            } else {
                Effects::NONE
            },
        })
    }
}
