//! Thread isolation and access to the user's desktop are distinct: an
//! interactive preview may accept input but still have a test root.
use std::cell::Cell;

pub(crate) const TEST_ROOT: &str = "ICON_LAYER_TEST_ROOT";

thread_local! {
    static ISOLATED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn isolate() {
    ISOLATED.set(true);
}

pub(crate) fn isolated() -> bool {
    ISOLATED.get()
}

pub(crate) fn personal() -> bool {
    !cfg!(test) && permits_personal(isolated(), std::env::var_os(TEST_ROOT).is_some())
}

fn permits_personal(isolated: bool, test_root: bool) -> bool {
    !isolated && !test_root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_ordinary_start_can_use_personal_data() {
        assert!(permits_personal(false, false));
        assert!(!permits_personal(false, true));
        assert!(!permits_personal(true, false));
        assert!(!permits_personal(true, true));
        assert!(!personal()); // Libtest never uses the user's profile.
    }

    #[test]
    fn isolation_belongs_to_the_current_thread() {
        assert!(!isolated());
        std::thread::spawn(|| {
            isolate();
            assert!(isolated());
            assert!(!personal());
            assert!(!std::thread::spawn(isolated).join().unwrap());
            assert!(isolated());
        })
        .join()
        .unwrap();
        assert!(!isolated());
    }
}
