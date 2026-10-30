//! UI-thread registrations. New chords are acquired before old ones are released.
mod keys;
use crate::{
    application::AppResult,
    domain::shortcuts::{Chord, ShortcutAction, Shortcuts},
};
pub(super) use keys::{from_virtual_key, is_extended, to_virtual_key};
use std::{
    collections::{BTreeMap, BTreeSet},
    marker::PhantomData,
    rc::Rc,
};
use windows_sys::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::*};

fn modifiers(chord: Chord) -> u32 {
    (if chord.control { MOD_CONTROL } else { 0 })
        | (if chord.alt { MOD_ALT } else { 0 })
        | (if chord.shift { MOD_SHIFT } else { 0 })
        | (if chord.win { MOD_WIN } else { 0 })
}
struct Registration {
    window: HWND,
    id: i32,
    chord: Chord,
    _thread: PhantomData<Rc<()>>,
}
impl Registration {
    fn new(window: HWND, id: i32, chord: Chord) -> AppResult<Self> {
        if unsafe {
            RegisterHotKey(
                window,
                id,
                modifiers(chord) | MOD_NOREPEAT,
                to_virtual_key(chord.key),
            )
        } == 0
        {
            return Err(format!(
                "{} 快捷键不可用：{}",
                chord.label(),
                std::io::Error::last_os_error()
            )
            .into());
        }
        Ok(Self {
            window,
            id,
            chord,
            _thread: PhantomData,
        })
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            UnregisterHotKey(self.window, self.id);
        }
    }
}
pub(super) struct Hotkey {
    window: HWND,
    registrations: BTreeMap<Chord, Registration>,
    bindings: Shortcuts,
}
pub(super) struct Update {
    window: HWND,
    enabled: bool,
    bindings: Shortcuts,
    new: BTreeMap<Chord, Registration>,
}
impl Hotkey {
    pub fn register(controller: HWND, bindings: &Shortcuts) -> AppResult<Self> {
        Ok(Self::prepare(controller, true, bindings, None)?
            .commit(None)
            .expect("enabled registration set"))
    }
    pub fn prepare(
        controller: HWND,
        enabled: bool,
        bindings: &Shortcuts,
        current: Option<&Self>,
    ) -> AppResult<Update> {
        bindings.validate()?;
        if current.is_some_and(|set| set.window != controller) {
            return Err("快捷键控制窗口已改变".into());
        }
        let mut staged = Update {
            window: controller,
            enabled,
            bindings: bindings.clone(),
            new: BTreeMap::new(),
        };
        if !enabled {
            return Ok(staged);
        }
        let mut used: BTreeSet<_> = current
            .into_iter()
            .flat_map(|set| set.registrations.values().map(|r| r.id))
            .collect();
        for (_, chord) in bindings.active() {
            if current.is_some_and(|set| set.registrations.contains_key(&chord)) {
                continue;
            }
            let id = (1..=16)
                .find(|id| !used.contains(id))
                .ok_or("快捷键注册编号已满")?;
            let registration = Registration::new(controller, id, chord)?;
            used.insert(id);
            staged.new.insert(chord, registration);
        }
        Ok(staged)
    }
    pub fn matches(&self, bindings: &Shortcuts) -> bool {
        &self.bindings == bindings
    }
    pub fn count(&self) -> usize {
        self.registrations.len()
    }
    pub fn action(&self, id: usize, message: isize) -> Option<ShortcutAction> {
        let registration = self.registrations.values().find(|r| r.id as usize == id)?;
        // Discard queued notifications for an obsolete/reused registration ID.
        if message as u32 & 0xffff != modifiers(registration.chord)
            || (message as u32 >> 16) != to_virtual_key(registration.chord.key)
        {
            return None;
        }
        self.bindings
            .active()
            .find_map(|(action, chord)| (chord == registration.chord).then_some(action))
    }
    pub fn message_for(&self, action: ShortcutAction) -> Option<(usize, isize)> {
        let chord = self.bindings.get(action)?;
        let registered = self.registrations.get(&chord)?;
        Some((
            registered.id as usize,
            ((to_virtual_key(chord.key) << 16) | modifiers(chord)) as isize,
        ))
    }
}
impl Update {
    pub fn commit(mut self, previous: Option<Hotkey>) -> Option<Hotkey> {
        let mut retained = previous.map(|old| old.registrations).unwrap_or_default();
        if !self.enabled {
            return None;
        }
        let mut registrations = BTreeMap::new();
        for (_, chord) in self.bindings.active() {
            let registration = self
                .new
                .remove(&chord)
                .or_else(|| retained.remove(&chord))
                .expect("staged chords are new or retained until commit");
            registrations.insert(chord, registration);
        }
        Some(Hotkey {
            window: self.window,
            registrations,
            bindings: self.bindings,
        })
    }
}
