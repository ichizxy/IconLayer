use super::*;
use Blank::{Arrange, Copy, Link};

const KEYS: Modifiers = Modifiers {
    control: false,
    shift: false,
    alt: false,
};
const CONTROL: Modifiers = Modifiers {
    control: true,
    ..KEYS
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..KEYS
};
const ALT: Modifiers = Modifiers { alt: true, ..KEYS };
const INTENTS: [(Modifiers, Blank); 8] = [
    (KEYS, Arrange),
    (SHIFT, Arrange),
    (CONTROL, Copy),
    (
        Modifiers {
            shift: true,
            ..CONTROL
        },
        Link,
    ),
    (ALT, Link),
    (
        Modifiers {
            control: true,
            ..ALT
        },
        Link,
    ),
    (Modifiers { shift: true, ..ALT }, Link),
    (
        Modifiers {
            shift: true,
            control: true,
            ..ALT
        },
        Link,
    ),
];
const MASKS: [Effects; 8] = [
    Effects::NONE,
    Effects::COPY,
    Effects::MOVE,
    Effects::LINK,
    Effects {
        copy: false,
        ..Effects::ALL
    },
    Effects {
        move_items: false,
        ..Effects::ALL
    },
    Effects {
        link: false,
        ..Effects::ALL
    },
    Effects::ALL,
];
const LEFT: Drag = Drag {
    internal: true,
    right: false,
    allowed: Effects::ALL,
};

#[derive(Clone, Copy, Debug)]
struct Grants {
    arrange: bool,
    create: bool,
}

impl LayoutAccess for Grants {
    fn can_arrange(&self) -> bool {
        self.arrange
    }
    fn can_create(&self) -> bool {
        self.create
    }
}

const PAIRS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

fn check_choices(drag: Drag, keys: Modifiers, intent: Blank, source: Effects) {
    let offer = drag.offer(keys, Effects::ALL, source);
    let layout = match (drag.internal, source) {
        (true, Effects::ALL) if drag.allowed.move_items => Effects::MOVE,
        (true, Effects::LINK) if drag.allowed.link => Effects::LINK,
        _ => Effects::NONE,
    };
    assert_eq!(offer.shelf(), layout, "{offer:?}");
    for (arrange, create) in PAIRS {
        let grants = Grants { arrange, create };
        let files = drag.internal && source == Effects::ALL && create;
        let actions = [
            (Arrange, layout, arrange && layout != Effects::NONE),
            (Copy, Effects::COPY, files && drag.allowed.copy),
            (Link, Effects::LINK, files && drag.allowed.link),
        ];
        let available = actions.into_iter().filter(|&(_, _, granted)| granted);
        let menu = available.clone().filter(|_| drag.right).map(|a| a.0);
        assert!(offer.menu(&grants).eq(menu), "{offer:?} {grants:?}");
        // Prefer the requested command, then file creation (copy before
        // link), then arrangement. Only right drags may use a fallback.
        let expected = available
            .filter(|a| drag.right || a.0 == intent)
            .min_by_key(|a| (a.0 != intent, a.0 == Arrange))
            .map(|a| (a.0, a.1));
        assert_eq!(offer.desktop(&grants), expected, "{offer:?} {grants:?}");
    }
}

#[test]
fn desktop_and_shelf_matrix() {
    for (keys, intent) in INTENTS {
        for source in [Effects::ALL, Effects::LINK] {
            for allowed in MASKS {
                for (internal, right) in PAIRS {
                    let drag = Drag {
                        internal,
                        right,
                        allowed,
                    };
                    check_choices(drag, keys, intent, source);
                }
            }
        }
    }
}

#[test]
fn release_rechecks_the_selected_action_without_substitution() {
    let full = Grants {
        arrange: true,
        create: true,
    };
    let auto = Grants {
        arrange: false,
        create: true,
    };
    let no_files = Grants {
        arrange: true,
        create: false,
    };
    let right = Drag {
        right: true,
        ..LEFT
    }
    .offer(KEYS, Effects::ALL, Effects::ALL);
    assert_eq!(right.desktop(&full), Some((Arrange, Effects::MOVE)));
    assert!(right.menu(&full).eq([Arrange, Copy, Link]));
    assert_eq!(right.effect(Copy, &full), Effects::COPY);
    assert_eq!(right.effect(Copy, &no_files), Effects::NONE);
    assert_eq!(right.effect(Arrange, &auto), Effects::NONE);
    let left = LEFT.offer(KEYS, Effects::ALL, Effects::ALL);
    assert_eq!(left.effect(Copy, &full), Effects::NONE);
    assert_eq!(left.desktop(&auto), None);
    assert_eq!(right.desktop(&auto), Some((Copy, Effects::COPY)));
}

#[test]
fn any_modifier_change_cancels_even_when_the_intent_is_unchanged() {
    for (previous, _) in INTENTS {
        for (current, _) in INTENTS {
            let release = LEFT.offer(current, Effects::ALL, Effects::ALL);
            assert_eq!(
                release.accepts(previous, Effects::MOVE),
                previous == current
            );
            assert!(!release.accepts(previous, Effects::NONE));
        }
    }
}

#[test]
fn hover_and_release_use_intersection_not_the_previous_result() {
    for allowed in MASKS {
        let drag = Drag { allowed, ..LEFT };
        for event in MASKS {
            for source in [Effects::LINK, Effects::ALL] {
                let offer = drag.offer(KEYS, event, source);
                let expected = Effects {
                    copy: allowed.copy && event.copy && source.copy,
                    move_items: allowed.move_items && event.move_items && source.move_items,
                    link: allowed.link && event.link && source.link,
                };
                assert_eq!(offer.allowed, expected);
                for effect in MASKS {
                    let result = offer.native(
                        false,
                        false,
                        |grant| {
                            assert_eq!(grant, expected);
                            effect
                        },
                        |_| unreachable!(),
                    );
                    assert_eq!(
                        result,
                        Effects {
                            copy: expected.copy && effect.copy,
                            move_items: expected.move_items && effect.move_items,
                            link: expected.link && effect.link,
                        }
                    );
                    assert_eq!(offer.accepts(KEYS, effect), result != Effects::NONE);
                }
            }
        }
    }
}

#[test]
fn external_bin_is_local_only_and_never_reports_move() {
    for (keys, _) in INTENTS {
        for allowed in MASKS {
            let offer = Drag {
                internal: false,
                allowed,
                ..LEFT
            }
            .offer(keys, Effects::ALL, Effects::ALL);
            for (bound, grant) in PAIRS {
                let eligible = keys == KEYS && allowed.move_items && bound;
                let check = |permanent: bool| {
                    assert!(eligible && !permanent);
                    grant
                };
                let effect = offer.native(true, bound, |_| panic!("external bin handler"), check);
                let accepted = eligible && grant;
                assert_eq!(
                    effect,
                    if accepted {
                        Effects::MOVE
                    } else {
                        Effects::NONE
                    }
                );
                assert_eq!(
                    offer.recycle(effect, bound, check),
                    accepted.then_some(Recycle {
                        permanent: false,
                        report: Effects::NONE,
                    })
                );
                assert_eq!(offer.recycle(effect, bound, |_| false), None);
            }
        }
    }
}

#[test]
fn internal_bin_requires_exact_move_and_explicit_permanent_grant() {
    for (keys, _) in INTENTS {
        for proposed in MASKS {
            let offer = LEFT.offer(keys, Effects::ALL, Effects::ALL);
            let eligible = matches!(keys, KEYS | SHIFT) && proposed == Effects::MOVE;
            let grant = |permanent: bool| {
                assert!(eligible);
                assert_eq!(permanent, keys == SHIFT);
                true
            };
            let effect = offer.native(true, false, |_| proposed, grant);
            assert_eq!(
                effect,
                if eligible {
                    Effects::MOVE
                } else {
                    Effects::NONE
                }
            );
            assert_eq!(
                offer.recycle(effect, false, grant),
                eligible.then_some(Recycle {
                    permanent: keys == SHIFT,
                    report: Effects::MOVE,
                })
            );
            assert_eq!(offer.recycle(effect, false, |_| false), None);
        }
    }
}

#[test]
fn owned_dialog_focus_orders_and_cancellation() {
    let mut focus = Focus::default();
    assert!(!focus.disabling());
    assert!(!focus.lost_to(Recipient::Owned));
    assert!(!focus.can_commit());
    for disable_first in [false, true] {
        focus = Focus::Committing;
        assert!(focus.can_commit());
        assert!(!focus.lost_to(Recipient::None));
        assert!(!focus.lost_to(Recipient::Foreign));
        if disable_first {
            assert!(focus.disabling());
            assert!(!focus.can_commit());
            assert!(focus.lost_to(Recipient::None));
        } else {
            assert!(focus.lost_to(Recipient::Owned));
            assert!(focus.disabling());
        }
        assert_eq!(focus, Focus::Dialog);
        assert!(focus.can_commit());
        focus.regained();
        assert_eq!(focus, Focus::Committing);
        assert!(focus.finish_confirmation(true));
        assert_eq!(focus, Focus::Inactive);
    }
    focus = Focus::Committing;
    assert!(focus.disabling());
    assert!(!focus.lost_to(Recipient::Foreign));
    focus.regained();
    assert!(!focus.finish_confirmation(true));
    assert_eq!(focus, Focus::Inactive);
    focus = Focus::Dialog;
    assert!(!focus.finish_confirmation(false));
    assert_eq!(focus, Focus::Inactive);
}
