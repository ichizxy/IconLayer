//! Logical input, independent of keyboard layout and native message numbers.
//! Resolve capture and auto-repeat before consulting the input method. Only
//! after it declines the key may the host reset type-ahead and route a chord.
use super::{Action, Command, CreateKind};

pub mod pointer;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
}

/// Navigation intents delivered to the model after routing a chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Space,
    All,
    Escape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Home,
    End,
    Left,
    Right,
    Up,
    Down,
    Space,
    Escape,
    Enter,
    Tab,
    Apps,
    Del,
    F2,
    F5,
    F10,
    A,
    C,
    M,
    N,
    V,
    X,
    Y,
    Z,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Consume,
    CancelPress,
    ConsultIme,
}

impl Code {
    pub fn accepts_system(self) -> bool {
        matches!(self, Self::F10 | Self::M | Self::Enter | Self::V)
    }

    pub fn cancels_capture(self) -> bool {
        self == Self::Escape
    }

    pub fn before_ime(self, held: bool, repeated: bool) -> Gate {
        // A repeated Escape may follow a popup dismissal. It must not clear
        // a cut, deselect items or exit the layer, but can still stop a drag.
        match self {
            _ if held && self.cancels_capture() => Gate::CancelPress,
            _ if held => Gate::Consume,
            Self::Escape | Self::F5 | Self::Space if repeated => Gate::Consume,
            _ => Gate::ConsultIme,
        }
    }

    pub fn clears_typing(self, keys: Mods) -> bool {
        use Code::*;
        keys.ctrl
            || matches!(
                self,
                Home | End
                    | Left
                    | Right
                    | Up
                    | Down
                    | Space
                    | Escape
                    | F5
                    | F2
                    | Apps
                    | F10
                    | Enter
            )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Pass,
    Consume,
    Run(Action),
    CycleShelf { backwards: bool },
    Popup,
    Navigate(Key),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    pub trial: bool,
    pub cut_pending: bool,
    pub repeated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    code: Code,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

// One declaration generates structural match constants, the exact displayed
// spelling, and both directions of the file binding. No run-time table scan.
macro_rules! shortcuts {
    (@name ctrl) => { "Ctrl+" };
    (@name alt) => { "Alt+" };
    (@name shift) => { "Shift+" };
    ($($name:ident = $code:ident($($modifier:ident),*) $(=> $cmd:ident)?;)+) => {
        $(const $name: Chord = Chord {
            code: Code::$code,
            $($modifier: true,)*
            ..Chord::PLAIN
        };)+

        pub mod hint {
            use super::Command;
            $(pub const $name: &str = concat!(
                $(shortcuts!(@name $modifier),)* stringify!($code)
            );)+

            pub const fn file(command: Command) -> &'static str {
                match command {
                    $($(Command::$cmd => $name,)?)+
                }
            }
        }

        impl Chord {
            fn file_command(self) -> Option<Command> {
                match self {
                    $($($name => Some(Command::$cmd),)?)+
                    _ => None,
                }
            }
        }
    };
}

shortcuts! {
    OPEN = Enter();
    PROPERTIES = Enter(alt);
    SETTINGS = M(ctrl, alt);
    REFRESH = F5();
    CANCEL_CUT = Escape();
    NEW_FOLDER = N(ctrl, shift);
    RENAME = F2() => Rename;
    COPY = C(ctrl) => Copy;
    CUT = X(ctrl) => Cut;
    PASTE = V(ctrl) => Paste;
    PASTE_LINK = V(ctrl, alt) => PasteLink;
    RECYCLE = Del() => Recycle;
    PERMANENT = Del(shift) => Permanent;
    UNDO = Z(ctrl) => Undo;
    REDO = Y(ctrl) => Redo;
}

/// Only management bindings can cross from a popup root into its children.
pub fn forwards(hint: &str) -> bool {
    matches!(
        hint,
        hint::SETTINGS | hint::REFRESH | hint::UNDO | hint::REDO
    )
}

impl Chord {
    const PLAIN: Self = Self {
        code: Code::Other,
        ctrl: false,
        shift: false,
        alt: false,
    };

    pub fn new(code: Code, keys: Mods, alt: bool) -> Self {
        Self {
            code,
            ctrl: keys.ctrl,
            shift: keys.shift,
            alt,
        }
    }

    fn without_shift(self) -> Self {
        Self {
            shift: false,
            ..self
        }
    }

    /// Only this chord needs the host's pending-cut state.
    pub fn checks_cut(self) -> bool {
        self == CANCEL_CUT
    }

    pub fn popup(self, system: bool) -> Option<&'static str> {
        if system && !self.alt {
            return None;
        }
        // A popup may have opened with Shift held for extended verbs.
        match self.without_shift() {
            SETTINGS => Some(hint::SETTINGS),
            PROPERTIES => Some(hint::PROPERTIES),
            REFRESH => Some(hint::REFRESH),
            // Resolve the Delete row now; sample Shift again at invocation.
            RECYCLE => Some(hint::RECYCLE),
            _ => self.file_command().map(hint::file),
        }
    }

    /// Direct file-command callers do not dispatch any fallback action.
    pub fn file(self, ctx: Context) -> Route {
        if ctx.trial {
            return Route::Pass;
        }
        let action = match self {
            PROPERTIES => Action::Properties,
            CANCEL_CUT if ctx.cut_pending => Action::CancelCut,
            NEW_FOLDER => Action::New(CreateKind::Folder),
            _ => match self.file_command() {
                Some(command) => Action::File(command),
                None => return Route::Pass,
            },
        };
        if ctx.repeated && action != Action::CancelCut {
            Route::Consume
        } else {
            Route::Run(action)
        }
    }

    /// For a desktop key admitted by the capture, repeat and IME gates.
    pub fn desktop(self, ctx: Context) -> Route {
        if self.code == Code::Tab && self.ctrl && !self.alt {
            return Route::CycleShelf {
                backwards: self.shift,
            };
        }
        let file = self.file(ctx);
        if file != Route::Pass {
            return file;
        }
        let once = |route| if ctx.repeated { Route::Consume } else { route };
        if self.without_shift() == SETTINGS {
            return once(Route::Run(Action::Settings));
        }
        // Other Enter and F5 combinations keep their desktop defaults.
        if self.code == OPEN.code {
            return once(Route::Run(Action::Open));
        }
        if self.code == REFRESH.code {
            return Route::Run(Action::Refresh);
        }
        use Code::*;
        Route::Navigate(match self.code {
            Apps | F10 if self.code == Apps || self.shift => return once(Route::Popup),
            Left => Key::Left,
            Right => Key::Right,
            Up => Key::Up,
            Down => Key::Down,
            Home => Key::Home,
            End => Key::End,
            Space => Key::Space,
            A if self.ctrl => Key::All,
            Escape => Key::Escape,
            _ => return Route::Pass,
        })
    }
}
