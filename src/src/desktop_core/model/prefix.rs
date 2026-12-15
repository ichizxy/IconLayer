//! Incremental search consumes committed text, never IME composition or key presses.
use super::Desktop;
use std::time::{Duration, Instant};

pub enum Committed {
    Utf16(u16),
    CodePoint(u32),
}

#[derive(Default)]
pub struct Prefix {
    high: Option<u16>,
    text: String,
    last: Option<Instant>,
}

impl Prefix {
    const TIMEOUT: Duration = Duration::from_secs(1);

    pub fn commit(&mut self, input: Committed, now: Instant, desktop: &mut Desktop) {
        let c = match input {
            Committed::Utf16(unit) => self.decode(unit),
            Committed::CodePoint(value) => {
                self.high = None;
                char::from_u32(value)
            }
        };
        if let Some(c) = c {
            self.push(c, now, desktop);
        }
    }

    fn decode(&mut self, unit: u16) -> Option<char> {
        let high = self.high.take();
        if (0xd800..=0xdbff).contains(&unit) {
            self.high = Some(unit);
            return None;
        }
        if (0xdc00..=0xdfff).contains(&unit) {
            return char::decode_utf16([high?, unit]).next()?.ok();
        }
        char::from_u32(unit as u32)
    }

    fn push(&mut self, c: char, now: Instant, desktop: &mut Desktop) {
        // Space selects on key-down. A translated shortcut or CR must
        // never turn into a second action.
        if c.is_control() || c == ' ' {
            return;
        }
        let incoming = c.to_lowercase();
        let fresh = self
            .last
            .is_none_or(|t| now.duration_since(t) >= Self::TIMEOUT);
        self.last = Some(now);
        if fresh || self.text.chars().eq(incoming.clone()) {
            self.text.clear();
        }
        let previous = self.text.len();
        self.text.extend(incoming);
        if !desktop.find_prefix(&self.text, previous == 0) && previous != 0 {
            // Retry just the new character (which may lowercase to multiple scalars).
            self.text.drain(..previous);
            desktop.find_prefix(&self.text, true);
        }
    }
}

#[test]
fn committed_prefix_resets_after_a_pause_and_ignores_confirmation() {
    let mut prefix = Prefix::default();
    let mut desktop = Desktop::default();
    let now = Instant::now();
    prefix.push('A', now, &mut desktop);
    assert_eq!(prefix.text, "a");
    prefix.push('\r', now + Duration::from_millis(950), &mut desktop);
    assert_eq!(prefix.last, Some(now));
    prefix.push('文', now + Duration::from_secs(1), &mut desktop);
    assert_eq!(prefix.text, "文");
    assert_eq!(prefix.decode(0xd800), None);
    assert_eq!(prefix.decode('a' as u16), Some('a'));
    assert_eq!(prefix.decode(0xdc00), None);
}

#[test]
fn cycling_extension_timeout_and_non_bmp_fallback_use_committed_characters() {
    use super::{LayoutItem, Rect, Screen, View};
    use Committed::{CodePoint, Utf16};
    let names = ["alpha", "atlas", "🚲车", "文"];
    let items = names
        .iter()
        .map(|&name| LayoutItem {
            key: None,
            unresolved_leaf: None,
            name: name.into(),
            kind: String::new(),
            size: None,
            modified: None,
        })
        .collect();
    let mut desktop = Desktop::listed(items, View::default());
    desktop
        .reflow(vec![Screen {
            id: "main".into(),
            work: Rect {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 800,
            },
            dpi: 96,
            physical_dpi: 96,
            line_px: 20,
            checkboxes: false,
            labels: names.iter().map(|s| vec![s.to_string()]).collect(),
        }])
        .unwrap();

    let mut prefix = Prefix::default();
    let start = Instant::now();
    for (c, expected) in [('A', 0), ('a', 1), ('A', 0)] {
        prefix.commit(Utf16(c as u16), start, &mut desktop);
        assert_eq!(desktop.focus(), Some(expected));
    }
    let next = start + Duration::from_millis(999);
    prefix.commit(Utf16('t' as u16), next, &mut desktop);
    assert_eq!(prefix.text, "at");
    assert_eq!(desktop.focus(), Some(1));
    let mut pair = [0; 2];
    '🚲'.encode_utf16(&mut pair);
    let [high, low] = pair;
    prefix.commit(Utf16(high), next, &mut desktop);
    assert_eq!(prefix.text, "at");
    prefix.commit(Utf16(low), next, &mut desktop);
    assert_eq!(prefix.text, "🚲");
    assert_eq!(desktop.focus(), Some(2));
    let expired = next + Duration::from_secs(1);
    prefix.commit(CodePoint('车' as u32), expired, &mut desktop);
    assert_eq!(prefix.text, "车");
    prefix.commit(Utf16(high), expired, &mut desktop);
    prefix.commit(CodePoint('文' as u32), expired, &mut desktop);
    prefix.commit(Utf16(low), expired, &mut desktop);
    assert_eq!(desktop.focus(), Some(3));
    prefix.commit(CodePoint('🚲' as u32), expired, &mut desktop);
    assert_eq!(desktop.focus(), Some(2));
}
