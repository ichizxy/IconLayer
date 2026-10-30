use crate::domain::shortcuts::Key;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
pub(in crate::platform::windows) fn is_extended(key: Key) -> bool {
    matches!(
        key,
        Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::Insert
            | Key::Delete
    )
}
pub(in crate::platform::windows) fn to_virtual_key(key: Key) -> u32 {
    match key {
        Key::Character(c) => c as u32,
        Key::Function(n) => u32::from(VK_F1) + u32::from(n) - 1,
        Key::Space => u32::from(VK_SPACE),
        Key::Enter => u32::from(VK_RETURN),
        Key::Escape => u32::from(VK_ESCAPE),
        Key::Tab => u32::from(VK_TAB),
        Key::Left => u32::from(VK_LEFT),
        Key::Right => u32::from(VK_RIGHT),
        Key::Up => u32::from(VK_UP),
        Key::Down => u32::from(VK_DOWN),
        Key::Home => u32::from(VK_HOME),
        Key::End => u32::from(VK_END),
        Key::PageUp => u32::from(VK_PRIOR),
        Key::PageDown => u32::from(VK_NEXT),
        Key::Insert => u32::from(VK_INSERT),
        Key::Delete => u32::from(VK_DELETE),
    }
}
pub(in crate::platform::windows) fn from_virtual_key(key: u16) -> Result<Key, String> {
    match key {
        0x30..=0x39 | 0x41..=0x5a => Ok(Key::Character(char::from_u32(u32::from(key)).unwrap())),
        value if (VK_F1..=VK_F24).contains(&value) => Ok(Key::Function((value - VK_F1 + 1) as u8)),
        VK_SPACE => Ok(Key::Space),
        VK_RETURN => Ok(Key::Enter),
        VK_ESCAPE => Ok(Key::Escape),
        VK_TAB => Ok(Key::Tab),
        VK_LEFT => Ok(Key::Left),
        VK_RIGHT => Ok(Key::Right),
        VK_UP => Ok(Key::Up),
        VK_DOWN => Ok(Key::Down),
        VK_HOME => Ok(Key::Home),
        VK_END => Ok(Key::End),
        VK_PRIOR => Ok(Key::PageUp),
        VK_NEXT => Ok(Key::PageDown),
        VK_INSERT => Ok(Key::Insert),
        VK_DELETE => Ok(Key::Delete),
        _ => Err("请选择字母、数字、功能键、空格或导航键".into()),
    }
}
