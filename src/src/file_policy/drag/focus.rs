//! An owned dialog can disable the surface before taking focus, or the
//! reverse. Neither sequence ends a released drop's validation lease.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Inactive,
    Committing,
    Disabling,
    Dialog,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recipient {
    None,
    Owned,
    Foreign,
}

impl Focus {
    pub fn regained(&mut self) {
        if *self == Self::Dialog {
            *self = Self::Committing;
        }
    }

    pub fn disabling(&mut self) -> bool {
        if *self == Self::Inactive {
            return false;
        }
        if *self != Self::Dialog {
            *self = Self::Disabling;
        }
        true
    }

    pub fn lost_to(&mut self, next: Recipient) -> bool {
        let owned = match next {
            Recipient::None => *self == Self::Disabling,
            Recipient::Owned => *self != Self::Inactive,
            Recipient::Foreign => false,
        };
        if owned {
            *self = Self::Dialog;
        }
        owned
    }

    pub fn can_commit(self) -> bool {
        matches!(self, Self::Committing | Self::Dialog)
    }

    pub fn finish_confirmation(&mut self, accepted: bool) -> bool {
        let previous = core::mem::take(self);
        accepted && previous != Self::Disabling
    }
}
