//! Desktop gestures after the host has routed panel capture and native drops.
//! The model owns selection, hit geometry and drag thresholds. A pending click
//! carries the original binding, never an instruction to read selection again.
use super::{Action, Command, Mods};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Interactive,
    LayoutOnly,
    SelectionOnly,
}

#[derive(Clone, Copy, Debug)]
pub struct Pointer {
    pub scope: Scope,
    pub right: bool,
    pub keys: Mods,
    pub alt: bool,
    pub single_click: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Click<T> {
    Open(T),
    Rename(T),
}

/// Probe only the geometry the pending action needs, before releasing capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    PressedItem,
    PressedLabel,
    Background,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Release<T> {
    Layout,
    Cancel,
    Popup { background: bool },
    Run(Action, T),
}

impl<T> Release<T> {
    pub fn commits_layout(&self) -> bool {
        matches!(self, Self::Layout | Self::Run(..))
    }
}

/// The text run is narrower than its cell. A selected item's name edits
/// on a second click, independently of Explorer's icon activation setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfPart {
    Name,
    Icon,
    Space,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfIntent {
    FirstName,
    Rename,
    Open,
}

impl Pointer {
    pub fn shelf_down(
        self,
        part: ShelfPart,
        double: bool,
        sole: bool,
        same_name: bool,
    ) -> Option<ShelfIntent> {
        if !self.plain_left() {
            return None;
        }
        match part {
            ShelfPart::Name if self.alt => None,
            ShelfPart::Name if sole && (!double || same_name) => Some(ShelfIntent::Rename),
            ShelfPart::Name if !double => Some(ShelfIntent::FirstName),
            ShelfPart::Name => None,
            ShelfPart::Space if sole && !self.alt && !double => Some(ShelfIntent::Open),
            _ if self.single_click != double => Some(ShelfIntent::Open),
            _ => None,
        }
    }

    fn plain_left(self) -> bool {
        self.scope == Scope::Interactive && !self.right && self.keys == Mods::default()
    }

    /// Called only for an item press (not a checkbox or a selection band).
    /// Both a slow second click and a double click can edit a selected title.
    pub fn down<T>(
        self,
        double: bool,
        was_sole_selection: bool,
        editable_label: impl FnOnce() -> bool,
        bind: impl FnOnce() -> T,
    ) -> Option<Click<T>> {
        if !self.plain_left() {
            return None;
        }
        if !self.single_click && was_sole_selection && !self.alt && editable_label() {
            Some(Click::Rename(bind()))
        } else if self.single_click != double {
            Some(Click::Open(bind()))
        } else {
            None
        }
    }

    /// A coalesced move may first cross the threshold on release. A drag
    /// supersedes either button's click, even if it ends back on the item.
    pub fn up<T>(
        self,
        click: Option<Click<T>>,
        dragging: bool,
        hit: impl Fn(Hit) -> bool,
    ) -> Release<T> {
        use Release::*;
        if dragging {
            return match self.scope {
                Scope::SelectionOnly => Cancel,
                Scope::Interactive | Scope::LayoutOnly => Layout,
            };
        }
        if self.right {
            return if self.scope != Scope::Interactive {
                Cancel
            } else if hit(Hit::PressedItem) {
                Popup { background: false }
            } else if hit(Hit::Background) {
                Popup { background: true }
            } else {
                Cancel
            };
        }
        if !self.plain_left() {
            return Layout;
        }
        match click {
            Some(Click::Open(item)) if hit(Hit::PressedItem) => Run(Action::Open, item),
            Some(Click::Rename(item))
                if !self.single_click && !self.alt && hit(Hit::PressedLabel) =>
            {
                Run(Action::File(Command::Rename), item)
            }
            _ => Layout,
        }
    }
}
