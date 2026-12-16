//! The presenter knows session-local choices, never Shell command IDs.
mod access;
mod input;
mod layout;
#[cfg(test)]
pub(in crate::menu) mod management;
mod paint;
mod probe;
mod scenarios;
mod window;
use crate::AppResult;
use std::path::Path;
use windows::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::HBITMAP,
};

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub label: String,
    /// Bound by the command provider. A tab in the label is only a display hint.
    pub accelerator: &'static str,
    /// Only the application's management group forwards its children's
    /// keyboard bindings to the root. Never search lazy Shell submenus.
    pub(crate) forward_accelerators: bool,
    /// A user folder is transparent to the shortcuts of its original rows.
    /// This is never set on extension submenus, even after loading.
    pub(in crate::menu) folder: bool,
    pub icon: String,
    /// Borrowed for this popup session. The provider keeps the bitmap alive.
    pub bitmap: HBITMAP,
    pub enabled: bool,
    pub checked: bool,
    pub(in crate::menu) default_item: bool,
    pub children: Vec<Row>,
    /// A session-local submenu key. User folders retain their static
    /// children for shortcuts; expanding loads the complete, ordered page.
    pub lazy: Option<usize>,
    pub command: Option<usize>,
}

type Loader<'a> = dyn Fn(usize) -> AppResult<Vec<Row>> + 'a;

fn no_children(_: usize) -> AppResult<Vec<Row>> {
    Ok(Vec::new())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Builtin,
    Custom,
}

impl Style {
    /// Only fixed themes use a painted popup. Following Windows means a
    /// native menu regardless of the system's current light/dark colors.
    pub(crate) fn for_mode(mode: desktop_settings::Mode) -> Option<Self> {
        use desktop_settings::ColorScheme;
        mode.fixed_scheme().map(|scheme| match scheme {
            ColorScheme::Light => Self::Builtin,
            ColorScheme::Dark => Self::Custom,
        })
    }
}

#[test]
fn native_menus_never_take_a_painted_style() {
    use desktop_settings::Mode;
    assert_eq!(Style::for_mode(Mode::Builtin), Some(Style::Builtin));
    assert_eq!(Style::for_mode(Mode::Custom), Some(Style::Custom));
    assert_eq!(Style::for_mode(Mode::Native), None);
}

pub fn show(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    style: Style,
    valid: &dyn Fn() -> bool,
) -> AppResult<Option<usize>> {
    show_lazy(owner, at, rows, style, valid, &no_children)
}

pub fn show_lazy(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    style: Style,
    valid: &dyn Fn() -> bool,
    load: &Loader<'_>,
) -> AppResult<Option<usize>> {
    if !valid() {
        return Ok(None);
    }
    let mut menu = input::Session::open(owner, at, rows, style)?.with_loader(load);
    loop {
        if let std::ops::ControlFlow::Break(choice) = menu.step(valid)?.1 {
            return Ok(choice);
        }
    }
}

pub fn exercise(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    style: Style,
    valid: &dyn Fn() -> bool,
    select: Option<usize>,
    png: &Path,
) -> AppResult<Option<usize>> {
    exercise_lazy(owner, at, rows, style, valid, select, png, &no_children)
}

#[allow(clippy::too_many_arguments)]
pub fn exercise_lazy(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    style: Style,
    valid: &dyn Fn() -> bool,
    select: Option<usize>,
    png: &Path,
    load: &Loader<'_>,
) -> AppResult<Option<usize>> {
    if !valid() {
        return Err("菜单会话失效".into());
    }
    let menu = input::Session::open(owner, at, rows, style)?.with_loader(load);
    probe::drive(menu, valid, select, png)
}

pub fn check(owner: HWND, dir: &Path) -> AppResult<()> {
    scenarios::run(owner, dir)
}
