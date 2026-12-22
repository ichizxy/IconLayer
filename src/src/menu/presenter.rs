//! The presenter knows session-local choices, never Shell command IDs.
mod access;
mod input;
mod layout;
#[cfg(test)]
pub(in crate::menu) mod management;
mod paint;
mod probe;
pub(in crate::menu) use probe::exercise_reopen;
#[cfg(test)]
pub(in crate::menu) use probe::route;
mod scenarios;
mod window;
use crate::{
    AppResult,
    failure::{HostError, HostResult},
};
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
    pub radio: bool,
    pub(in crate::menu) default_item: bool,
    pub children: Vec<Row>,
    /// A session-local submenu key. User folders retain their static
    /// children for shortcuts; expanding loads the complete, ordered page.
    pub lazy: Option<usize>,
    pub command: Option<usize>,
}

pub(in crate::menu) enum Local {
    Paint,
    Cancel,
    Return(crate::model::Point),
    Dismiss,
    Selected(usize),
}
#[derive(Clone, Copy)]
pub(in crate::menu) struct Trigger {
    pub parent: HWND,
    pub rect: crate::model::Rect,
}
#[cfg(test)]
pub(in crate::menu) use scenarios::mixed::sample;
type LocalPopup<'a> = dyn Fn(usize, Trigger) -> HostResult<Local> + 'a;
// The native mirror and painted presenter must propagate the same
// revalidation error after Shell callbacks have pumped messages.
pub(super) type Loader<'a, E = HostError> = dyn Fn(usize) -> Result<Vec<Row>, E> + 'a;

fn no_children<E>(_: usize) -> Result<Vec<Row>, E> {
    Ok(Vec::new())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style(desktop_settings::Mode);

impl Style {
    /// Retain the registered identity even when several menus share a scheme.
    pub(crate) fn for_mode(mode: desktop_settings::Mode) -> Option<Self> {
        mode.design().definition().menu.map(|_| Self(mode))
    }

    fn painted() -> impl Iterator<Item = Self> {
        desktop_settings::Mode::ALL
            .into_iter()
            .filter_map(Self::for_mode)
    }
}

#[test]
fn native_menus_never_take_a_painted_style() {
    use desktop_settings::Mode;
    for mode in Mode::ALL {
        assert_eq!(
            Style::for_mode(mode).map(|style| style.0),
            mode.design().menu_face(false).map(|_| mode)
        );
    }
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
    load: &Loader<'_, String>,
) -> AppResult<Option<usize>> {
    show_session(
        owner,
        at,
        rows,
        style,
        valid,
        &|key| load(key).map_err(HostError::from),
        &|_| Ok(()),
        &|_, _| Ok(Local::Paint),
    )
    .map_err(Into::into)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show_session(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    style: Style,
    valid: &dyn Fn() -> bool,
    load: &Loader<'_>,
    close: &dyn Fn(usize) -> AppResult<()>,
    local: &LocalPopup<'_>,
) -> HostResult<Option<usize>> {
    if !valid() {
        return Ok(None);
    }
    let mut menu = input::Session::open(owner, at, rows, style)?
        .with_loader(load)
        .with_close(close)
        .with_local(local);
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
    load: &Loader<'_, String>,
) -> AppResult<Option<usize>> {
    exercise_session(
        owner,
        at,
        rows,
        style,
        valid,
        select,
        png,
        &|key| load(key).map_err(HostError::from),
        &|_| Ok(()),
    )
    .map_err(Into::into)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn exercise_session(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    style: Style,
    valid: &dyn Fn() -> bool,
    select: Option<usize>,
    png: &Path,
    load: &Loader<'_>,
    close: &dyn Fn(usize) -> AppResult<()>,
) -> HostResult<Option<usize>> {
    if !valid() {
        return Err("菜单会话失效".into());
    }
    let menu = input::Session::open(owner, at, rows, style)?
        .with_loader(load)
        .with_close(close);
    probe::drive(menu, valid, select, png)
}

pub fn check(owner: HWND, dir: &Path) -> AppResult<()> {
    scenarios::run(owner, dir)
}
