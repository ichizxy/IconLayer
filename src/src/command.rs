//! The Windows host supplies stamped directory and selection bindings.
use crate::snapshot::Bound;
pub(crate) use icon_kernel::command::input;
pub use icon_kernel::command::{Action, FileTarget, ShelfAction};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
pub(crate) type Request<'a> = icon_kernel::command::Request<'a, Bound>;

/// The desktop and projected popups share one logical keyboard.
pub(crate) fn key_code(key: VIRTUAL_KEY) -> input::Code {
    use input::Code::*;
    match key {
        VK_HOME => Home,
        VK_END => End,
        VK_LEFT => Left,
        VK_RIGHT => Right,
        VK_UP => Up,
        VK_DOWN => Down,
        VK_SPACE => Space,
        VK_ESCAPE => Escape,
        VK_RETURN => Enter,
        VK_TAB => Tab,
        VK_APPS => Apps,
        VK_DELETE => Del,
        VK_F2 => F2,
        VK_F5 => F5,
        VK_F10 => F10,
        VK_A => A,
        VK_C => C,
        VK_M => M,
        VK_N => N,
        VK_V => V,
        VK_X => X,
        VK_Y => Y,
        VK_Z => Z,
        _ => Other,
    }
}

#[test]
fn desktop_keys_keep_navigation_and_context_menu_bindings() {
    use crate::model::{Key, Mods};
    use input::{Chord, Context, Route::*};
    let ctx = Context {
        trial: false,
        repeated: false,
        cut_pending: false,
    };
    for (key, ctrl, shift, route) in [
        (VK_HOME, false, false, Navigate(Key::Home)),
        (VK_END, false, false, Navigate(Key::End)),
        (VK_LEFT, false, true, Navigate(Key::Left)),
        (VK_RIGHT, true, false, Navigate(Key::Right)),
        (VK_UP, true, true, Navigate(Key::Up)),
        (VK_DOWN, false, false, Navigate(Key::Down)),
        (VK_SPACE, true, false, Navigate(Key::Space)),
        (VK_ESCAPE, false, false, Navigate(Key::Escape)),
        (VK_A, true, false, Navigate(Key::All)),
        (VK_TAB, true, false, CycleShelf { backwards: false }),
        (VK_TAB, true, true, CycleShelf { backwards: true }),
        (VK_APPS, false, false, Popup),
        (VK_F10, false, true, Popup),
        (VK_F10, false, false, Pass),
        (VK_F4, false, false, Pass),
    ] {
        let chord = Chord::new(key_code(key), Mods { ctrl, shift }, false);
        assert_eq!(chord.desktop(ctx), route, "{key:?}");
    }
}

pub(crate) fn is_directory(item: &Bound) -> bool {
    item.version.is_some_and(|v| v.is_directory())
}

pub(crate) fn paste_destination<'a>(root: &'a Bound, items: &'a [Bound]) -> Option<&'a Bound> {
    icon_kernel::command::paste_destination(root, items, is_directory)
}

#[test]
fn file_intents_keep_the_original_targets_and_paste_scope() -> crate::AppResult<()> {
    use crate::operations::{Command::*, create};
    let path = crate::fixture::fresh_dir("command-target")?;
    let root = Bound::directory(&path)?;
    let child = create::in_directory(create::Kind::Folder, &root)?;
    let file = create::in_directory(create::Kind::Text("txt"), &root)?;
    let selection = [child, file];
    for cmd in [Copy, Cut, Recycle, Permanent, Rename] {
        let request = Request::bind(Action::File(cmd), &root, &selection, 42);
        assert!(std::ptr::eq(request.items, &selection[..]));
        assert_eq!(request.revision, 42);
    }
    assert_eq!(paste_destination(&root, &[]), Some(&root));
    assert!(paste_destination(&root, &selection).is_none());
    assert!(paste_destination(&root, &selection[1..]).is_none());
    let folder = paste_destination(&root, &selection[..1]).unwrap();
    assert_eq!(folder, &selection[0]);
    for cmd in [Paste, PasteLink, Undo, Redo] {
        let request = Request::bind(Action::File(cmd), &root, &selection[..1], 42);
        assert!(request.items.is_empty());
        assert_eq!(request.dir, &root);
    }
    Ok(())
}
