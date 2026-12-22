//! One physical press, fixed to a desktop gesture or a panel at DOWN.
//! Only the button's double-click history survives cancellation or handoff.
use super::*;
use crate::{
    command::input::pointer::{Click, Hit, Pointer, Release},
    shelf::PanelId,
};

#[derive(Default)]
pub(in crate::window) struct Mouse {
    active: Option<Press>,
    serial: u64,
    panel_down: [bool; 2],
}

struct Press {
    right: bool,
    gesture: Gesture,
}

enum Gesture {
    Capturing,
    Desktop(Option<Click<Bound>>),
    Panel {
        id: PanelId,
        unpainted_move: Cell<Option<Instant>>,
    },
}

// The host must drop its borrow before SetFocus and SetCapture.
pub(in crate::window) struct Down {
    serial: u64,
    right: bool,
    double: bool,
    from_panel: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::window) enum Owner {
    Desktop,
    Panel(PanelId),
}

#[derive(Debug, PartialEq, Eq)]
enum AfterDown {
    Done,
    StartPanel,
    ReleaseCapture,
}

impl Mouse {
    pub(in crate::window) fn held(&self) -> bool {
        self.active.is_some()
    }

    pub(in crate::window) fn acquiring(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|p| matches!(p.gesture, Gesture::Capturing))
    }

    // CS_DBLCLKS pairs presses on the HWND, not the item. Even a conflicting
    // DOWN consumes this button's pair, but must not start another gesture.
    fn begin(&mut self, right: bool, double: bool) -> Option<Down> {
        let from_panel = std::mem::take(&mut self.panel_down[right as usize]);
        if self.held() && !self.acquiring() {
            return None;
        }
        // SetFocus and SetCapture can both run a second complete gesture.
        // Mark this one cancellable before either call; only its ticket may resume.
        self.serial = self.serial.wrapping_add(1);
        self.active = Some(Press {
            right,
            gesture: Gesture::Capturing,
        });
        Some(Down {
            serial: self.serial,
            right,
            double,
            from_panel,
        })
    }

    pub(in crate::window) fn awaiting_capture(&self, down: &Down) -> bool {
        down.serial == self.serial && self.acquiring()
    }

    fn capture(
        &mut self,
        down: Down,
        panel: Option<PanelId>,
        captured: bool,
        desktop: impl FnOnce() -> Option<Click<Bound>>,
    ) -> AfterDown {
        if !self.awaiting_capture(&down) {
            // Release only a stale capture, never the nested owner's.
            return if captured && !self.held() {
                AfterDown::ReleaseCapture
            } else {
                AfterDown::Done
            };
        }
        self.active = None;
        let Down {
            right,
            double,
            from_panel,
            ..
        } = down;
        if panel.is_some() {
            self.panel_down[right as usize] = !double;
        }
        if !captured {
            return AfterDown::Done;
        }
        if let Some(id) = panel {
            self.active = Some(Press {
                right,
                gesture: Gesture::Panel {
                    id,
                    unpainted_move: Cell::default(),
                },
            });
            return if right {
                AfterDown::Done
            } else {
                AfterDown::StartPanel
            };
        }
        if double && from_panel {
            // An expanding panel exposed a different target. Even down()
            // alone could select it or collapse an existing selection.
            return AfterDown::ReleaseCapture;
        }
        self.active = Some(Press {
            right,
            gesture: Gesture::Desktop(desktop()),
        });
        AfterDown::Done
    }

    pub(in crate::window) fn owner(&self, right: bool) -> Option<Owner> {
        let press = self.active.as_ref().filter(|p| p.right == right)?;
        Some(match press.gesture {
            Gesture::Capturing => return None,
            Gesture::Desktop(_) => Owner::Desktop,
            Gesture::Panel { id, .. } => Owner::Panel(id),
        })
    }

    pub(in crate::window) fn panel(&self) -> Option<PanelId> {
        match self.active.as_ref()?.gesture {
            Gesture::Panel { id, .. } => Some(id),
            Gesture::Capturing | Gesture::Desktop(_) => None,
        }
    }

    pub(in crate::window) fn drag_button(&self) -> Option<bool> {
        let press = self.active.as_ref()?;
        matches!(press.gesture, Gesture::Desktop(_)).then_some(press.right)
    }

    // A matched UP can have no click (band, checkbox, modifiers, ...).
    // A mismatched or late UP must leave the current press untouched.
    fn take_desktop(&mut self, right: bool) -> Option<Option<Click<Bound>>> {
        let press = self.active.as_mut().filter(|p| p.right == right)?;
        let Gesture::Desktop(click) = &mut press.gesture else {
            return None;
        };
        let click = click.take();
        self.active = None;
        Some(click)
    }

    fn cancel(&mut self) -> bool {
        self.active.take().is_some()
    }

    fn pending_move(&self) -> Option<&Cell<Option<Instant>>> {
        match &self.active.as_ref()?.gesture {
            Gesture::Panel { unpainted_move, .. } => Some(unpainted_move),
            Gesture::Capturing | Gesture::Desktop(_) => None,
        }
    }

    pub(in crate::window) fn drag_paint_due(&self) -> bool {
        self.pending_move()
            .is_some_and(crate::animation::drag_paint_due)
    }

    pub(in crate::window) fn painted(&self) {
        if let Some(pending) = self.pending_move() {
            pending.set(None);
        }
    }
}

// Apply mouse decisions to the model without retaining a borrow across
// Windows calls. A drag handoff ends the press but keeps the model's ghost.
impl State {
    pub(in crate::window) fn mouse(&self) -> &Mouse {
        &self.mouse
    }

    pub(in crate::window) fn begin_press(&mut self, right: bool, double: bool) -> Option<Down> {
        self.mouse.begin(right, double)
    }

    pub(in crate::window) fn capture_press(
        &mut self,
        down: Down,
        point: Point,
        pointer: Pointer,
        captured: bool,
    ) -> bool {
        let panel = self.panel_at(point);
        let double = down.double;
        let desktop = &mut self.desktop;
        let next = self.mouse.capture(down, panel, captured, || {
            // Selection changes in down(). Only a previously sole selection
            // can be the second click on an editable title.
            let prior = {
                let mut ids = desktop.selection();
                ids.next().filter(|_| ids.next().is_none())
            };
            if pointer.right {
                context_down(desktop, point);
            } else {
                desktop.down(point, pointer.keys);
            }
            desktop.pressed().and_then(|id| {
                pointer.down(
                    double,
                    prior == Some(id),
                    || {
                        self.listing.version(id).is_some_and(|v| v.local())
                            && !self.source.disconnected(&self.listing.items()[id].source)
                            && desktop.on_label(id, point)
                    },
                    || self.listing.bind(&self.source, id),
                )
            })
        });
        if next == AfterDown::StartPanel {
            desktop.board.down_at(point, Instant::now());
            desktop.sync_board();
        }
        next == AfterDown::ReleaseCapture
    }

    pub(in crate::window) fn release_hit(&self, point: Point, hit: Hit) -> bool {
        match (hit, self.desktop.pressed()) {
            (Hit::PressedItem, Some(id)) => self.desktop.hit(point) == Some(id),
            (Hit::PressedLabel, Some(id)) => self.desktop.on_label(id, point),
            (Hit::Background, None) => {
                self.desktop.hit(point).is_none() && self.panel_at(point).is_none()
            }
            _ => false,
        }
    }

    pub(in crate::window) fn desktop_up(
        &mut self,
        pointer: Pointer,
        point: Point,
    ) -> Option<Release<Bound>> {
        let click = self.mouse.take_desktop(pointer.right)?;
        // ReleaseCapture can unpin a bottom title or dismiss a caption.
        let release = pointer.up(click, self.desktop.dragging(), |hit| {
            self.release_hit(point, hit)
        });
        if release.commits_layout() {
            self.layout_up(point);
        } else {
            self.desktop.cancel();
        }
        Some(release)
    }

    pub(in crate::window) fn hand_off_drag(&mut self, right: bool) -> bool {
        self.mouse.take_desktop(right).is_some()
    }

    pub(in crate::window) fn cancel_press(&mut self) -> bool {
        self.desktop.cancel();
        self.mouse.cancel()
    }
}

// Background commands preserve focus, range anchor and selection for both
// physical presses and WM_CONTEXTMENU.
pub(in crate::window) fn context_down(desktop: &mut Desktop, point: Point) -> bool {
    let background = desktop.hit(point).is_none();
    if !background {
        desktop.right_down(point);
    }
    background
}

#[cfg(test)]
impl Mouse {
    pub(in crate::window) fn pending_click(&self) -> Option<&Click<Bound>> {
        match &self.active.as_ref().expect("expected active press").gesture {
            Gesture::Desktop(click) => click.as_ref(),
            Gesture::Capturing | Gesture::Panel { .. } => None,
        }
    }

    pub(in crate::window) fn unpainted_move(&self) -> Option<Instant> {
        self.pending_move().expect("expected panel press").get()
    }

    pub(in crate::window) fn age_unpainted_move(&self) {
        let pending = self.pending_move().expect("expected panel press");
        let first = pending.get().expect("expected an unpainted move");
        pending.set(Some(first - Duration::from_secs(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_desktop_capture_never_selects_or_arms_a_click() {
        let mut mouse = Mouse::default();
        for right in [false, true] {
            let down = mouse.begin(right, false).unwrap();
            let mut selected = false;
            mouse.capture(down, None, false, || {
                selected = true;
                Some(Click::Open(Bound::item("failed".into(), None)))
            });
            assert!(!selected && !mouse.held());
            assert_eq!(mouse.take_desktop(right), None);
        }
    }

    #[test]
    fn cancelled_or_superseded_capture_cannot_resume_after_a_nested_up() {
        let mut mouse = Mouse::default();
        for nested in [false, true] {
            let down = mouse.begin(false, false).unwrap();
            if nested {
                let later = mouse.begin(false, false).unwrap();
                mouse.capture(later, None, true, || None);
                assert_eq!(mouse.take_desktop(false), Some(None));
            } else {
                mouse.cancel();
            }
            let next = mouse.capture(down, None, true, || panic!("resumed stale press"));
            assert_eq!(next, AfterDown::ReleaseCapture);
            assert!(!mouse.held());
            assert_eq!(mouse.take_desktop(false), None);
        }
    }

    #[test]
    fn matching_up_alone_takes_the_original_desktop_click_once() {
        let mut mouse = Mouse::default();
        let original = Bound::item("original".into(), None);
        let down = mouse.begin(false, false).unwrap();
        mouse.capture(down, None, true, || Some(Click::Open(original.clone())));
        assert_eq!(mouse.owner(true), None);
        assert_eq!(mouse.take_desktop(true), None);
        assert_eq!(mouse.owner(false), Some(Owner::Desktop));
        assert_eq!(mouse.drag_button(), Some(false));
        assert_eq!(mouse.take_desktop(false), Some(Some(Click::Open(original))));
        assert!(!mouse.held());
        assert_eq!(mouse.take_desktop(false), None);
        assert!(!mouse.cancel());
        let down = mouse.begin(true, false).unwrap();
        mouse.capture(down, None, true, || None);
        assert_eq!(mouse.take_desktop(true), Some(None));
    }

    #[test]
    fn a_cancelled_panel_blocks_only_its_own_next_double_click() {
        let mut mouse = Mouse::default();
        for right in [true, false] {
            let down = mouse.begin(right, false).unwrap();
            let next = mouse.capture(down, Some(7), true, || unreachable!());
            assert_eq!(next == AfterDown::StartPanel, !right);
            assert_eq!(mouse.owner(right), Some(Owner::Panel(7)));
            assert_eq!(mouse.take_desktop(right), None);
            assert_eq!(mouse.drag_button(), None);
            assert!(!mouse.drag_paint_due());
            assert!(mouse.unpainted_move().is_some());
            assert!(mouse.cancel());
            assert!(mouse.pending_move().is_none());
            let other = mouse.begin(!right, true).unwrap();
            mouse.capture(other, None, true, || None);
            assert_eq!(mouse.take_desktop(!right), Some(None));
            let double = mouse.begin(right, true).unwrap();
            assert_eq!(
                mouse.capture(double, None, true, || unreachable!()),
                AfterDown::ReleaseCapture
            );
            assert!(!mouse.held());
            let fresh = mouse.begin(right, true).unwrap();
            mouse.capture(fresh, None, true, || None);
            assert_eq!(mouse.take_desktop(right), Some(None));
        }
    }

    #[test]
    fn a_conflicting_down_cannot_replace_the_owner_during_capture() {
        let mut mouse = Mouse::default();
        let outer = mouse.begin(false, false).unwrap();
        let nested = mouse.begin(true, false).unwrap();
        mouse.capture(nested, Some(3), true, || unreachable!());
        assert_eq!(
            mouse.capture(outer, None, true, || unreachable!()),
            AfterDown::Done
        );
        assert_eq!(mouse.owner(true), Some(Owner::Panel(3)));
        assert!(mouse.begin(false, false).is_none());
        assert!(mouse.cancel());
        let no_capture = mouse.begin(false, false).unwrap();
        mouse.capture(no_capture, Some(8), false, || unreachable!());
        assert!(!mouse.held());
    }
}
