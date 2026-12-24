//! Application intents, snapshot binding and file command policy.
//! No handles, file system, clipboard or menu provider are required.
pub mod dispatch;
pub mod input;
mod outcome;
#[cfg(test)]
mod tests;
pub use outcome::{Outcome, ResultItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    // Existing menu commands use ascending order except for Modified.
    Name,
    Type,
    Size,
    Modified,
    NameDescending,
    TypeDescending,
    SizeDescending,
    ModifiedAscending,
    Extension,
    ExtensionDescending,
}

impl Sort {
    /// The legacy menu has one command per column, regardless of direction.
    pub fn default_order(self) -> Self {
        match self {
            Self::NameDescending => Self::Name,
            Self::TypeDescending => Self::Type,
            Self::SizeDescending => Self::Size,
            Self::ModifiedAscending => Self::Modified,
            Self::ExtensionDescending => Self::Extension,
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSize {
    Small,
    Medium,
    Large,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutAction {
    Sort(Sort),
    Size(IconSize),
    Auto,
    Grid,
    Visible,
    Reset,
    Undo,
    Redo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Copy,
    Cut,
    Paste,
    PasteLink,
    Recycle,
    Permanent,
    Rename,
    Undo,
    Redo,
}

/// Built-in text formats in creation order. The host supplies localized
/// captions, mnemonics and any externally registered document templates.
#[derive(Clone, Copy)]
pub struct TextFormat {
    pub kind: CreateKind,
    pub name: &'static str,
    initial: &'static [u8],
}

impl TextFormat {
    const fn new(extension: &'static str, name: &'static str, initial: &'static [u8]) -> Self {
        Self {
            kind: CreateKind::Text(extension),
            name,
            initial,
        }
    }
}

pub const TEXT_FORMATS: &[TextFormat] = &[
    TextFormat::new("txt", "TXT", b""),
    TextFormat::new("md", "Markdown", b""),
    TextFormat::new("csv", "CSV", b""),
    TextFormat::new("json", "JSON", b"{}\r\n"),
    TextFormat::new("yaml", "YAML", b""),
    TextFormat::new(
        "xml",
        "XML",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<root/>\r\n",
    ),
    TextFormat::new("log", "LOG", b""),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CreateKind {
    Folder,
    Text(&'static str),
    Office(&'static str),
}
impl CreateKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Text(ext) | Self::Office(ext) => ext,
        }
    }
    pub fn initial(self) -> &'static [u8] {
        TEXT_FORMATS
            .iter()
            .find(|format| format.kind == self)
            .map_or(b"", |format| format.initial)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShelfAction {
    CreateBox,
    CreateDock,
    Collect,
    Manage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Shelf(ShelfAction),
    CustomizeIcon,
    Settings,
    Refresh,
    Open,
    Properties,
    CancelCut,
    ByName,
    ByType,
    Layout(LayoutAction),
    New(CreateKind),
    File(Command),
}

/// File history and layout history share a shortcut. The layout gets
/// first refusal in both menu presentation and command execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileTarget {
    Selection,
    Paste,
    History(LayoutAction),
}

impl Command {
    pub fn tag(self) -> &'static str {
        use Command::*;
        match self {
            Copy => "copy",
            Cut => "cut",
            Paste => "paste",
            PasteLink => "pastelink",
            Recycle => "delete",
            Permanent => "permanent",
            Rename => "rename",
            Undo => "undo",
            Redo => "redo",
        }
    }

    pub fn delete(shift: bool) -> Self {
        if shift {
            Self::Permanent
        } else {
            Self::Recycle
        }
    }

    /// Offer the layout history first, in the requested direction only.
    /// Falling back is allowed only before invoking either history.
    pub fn preferred_layout(
        self,
        available: impl FnOnce(LayoutAction) -> bool,
    ) -> Option<LayoutAction> {
        match self.target() {
            FileTarget::History(action) if available(action) => Some(action),
            _ => None,
        }
    }

    pub fn target(self) -> FileTarget {
        use Command::*;
        match self {
            Copy | Cut | Recycle | Permanent | Rename => FileTarget::Selection,
            Paste | PasteLink => FileTarget::Paste,
            Undo => FileTarget::History(LayoutAction::Undo),
            Redo => FileTarget::History(LayoutAction::Redo),
        }
    }
}

impl Action {
    /// Stable application identifier for projection and tracing, never an execution token.
    pub fn tag(self) -> &'static str {
        match self {
            Action::Shelf(command) => match command {
                ShelfAction::CreateBox => "shelf-create-box",
                ShelfAction::CreateDock => "shelf-create-dock",
                ShelfAction::Collect => "shelf-collect",
                ShelfAction::Manage => "shelf-manage",
            },
            Action::Settings => "settings",
            Action::CustomizeIcon => "customize-icon",
            Action::Refresh => "refresh",
            Action::Open => "open",
            Action::Properties => "properties",
            Action::CancelCut => "cancel-cut",
            Action::ByName => "name",
            Action::ByType => "type",
            Action::Layout(action) => {
                use self::{IconSize as I, LayoutAction::*, Sort as S};
                match action {
                    Sort(S::Size | S::SizeDescending) => "size",
                    Sort(S::Modified | S::ModifiedAscending) => "modified",
                    Sort(S::Name | S::NameDescending) => "name",
                    Sort(S::Type | S::TypeDescending) => "type",
                    Sort(S::Extension | S::ExtensionDescending) => "extension",
                    Size(I::Small) => "small",
                    Size(I::Medium) => "medium",
                    Size(I::Large) => "large",
                    Auto => "auto",
                    Grid => "grid",
                    Visible => "visible",
                    Reset => "reset",
                    Undo => "undo",
                    Redo => "redo",
                }
            }
            Action::New(kind) => kind.name(),
            Action::File(cmd) => cmd.tag(),
        }
    }

    /// Resolve a popup against its original snapshot. Shift is sampled at
    /// invocation, not when the menu was opened for extended verbs.
    pub fn menu_target<'a, T>(
        self,
        root: &'a T,
        items: &'a [T],
        shift: bool,
        is_directory: impl Fn(&T) -> bool,
    ) -> Option<(Self, &'a T)> {
        match self {
            Self::File(Command::Recycle) => Some((Self::File(Command::delete(shift)), root)),
            Self::File(cmd) if cmd.target() == FileTarget::Paste => {
                paste_destination(root, items, is_directory).map(|dir| (self, dir))
            }
            _ => Some((self, root)),
        }
    }

    pub fn uses_selection(self) -> bool {
        match self {
            Self::Shelf(_) | Self::CustomizeIcon | Self::Open | Self::Properties => true,
            Self::File(cmd) => cmd.target() == FileTarget::Selection,
            Self::Settings
            | Self::Refresh
            | Self::CancelCut
            | Self::ByName
            | Self::ByType
            | Self::Layout(_)
            | Self::New(_) => false,
        }
    }
}

/// Borrow the snapshot, not a live selection. The host remains responsible
/// for checking identity and revision before any external effect.
pub struct Request<'a, T> {
    pub action: Action,
    pub dir: &'a T,
    pub items: &'a [T],
    pub revision: u64,
}

impl<'a, T> Request<'a, T> {
    pub fn bind(action: Action, dir: &'a T, selection: &'a [T], revision: u64) -> Self {
        let items = if action.uses_selection() {
            selection
        } else {
            &[]
        };
        Self {
            action,
            dir,
            items,
            revision,
        }
    }
}

/// A context click may explicitly target a folder. Keyboard paste instead
/// binds the current directory even if a child happens to be selected.
pub fn paste_destination<'a, T>(
    root: &'a T,
    items: &'a [T],
    is_directory: impl Fn(&T) -> bool,
) -> Option<&'a T> {
    match items {
        [] => Some(root),
        [item] if is_directory(item) => Some(item),
        _ => None,
    }
}

/// A file service receives only the arguments it can act on. A rename
/// initially needs just its one target; the name comes from a separate edit.
#[derive(Debug, PartialEq, Eq)]
pub enum FileOperation<'a, T> {
    Publish { items: &'a [T], cut: bool },
    Paste { dir: &'a T, link: bool },
    Erase { items: &'a [T], permanent: bool },
    Rename(&'a T),
    Replay(Command),
}

impl Command {
    /// Used for both eligibility and execution. Identity, locality, paste
    /// permissions and the contents of history belong to the host.
    pub fn operation<'a, T>(self, items: &'a [T], dir: &'a T) -> Option<FileOperation<'a, T>> {
        use Command::*;
        Some(match self {
            Copy | Cut if !items.is_empty() => FileOperation::Publish {
                items,
                cut: self == Cut,
            },
            Recycle | Permanent if !items.is_empty() => FileOperation::Erase {
                items,
                permanent: self == Permanent,
            },
            Rename => {
                let [item] = items else { return None };
                FileOperation::Rename(item)
            }
            Paste | PasteLink => FileOperation::Paste {
                dir,
                link: self == PasteLink,
            },
            Undo | Redo => FileOperation::Replay(self),
            Copy | Cut | Recycle | Permanent => return None,
        })
    }
}
