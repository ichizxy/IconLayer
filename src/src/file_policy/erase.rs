//! Recycle and permanent deletion share stop conditions, not providers.
use core::cell::Cell;
use icon_kernel::command::{Outcome, ResultItem};

#[cfg(test)]
mod tests;

/// The host calls the supplied gate at each native commit point. A lost
/// grant leaves the current item untouched; a provider error counts it as
/// failed. Only a definite item-local failure permits trying the next one.
pub fn batch<T, E>(
    items: &[T],
    check: &dyn Fn() -> Result<(), E>,
    mut one: impl FnMut(&T, &dyn Fn() -> Result<(), E>) -> Result<ResultItem, E>,
) -> Outcome {
    let mut out = Outcome::batch(items.len());
    for src in items {
        // Remember the denial without probing a possibly renewed grant.
        let revoked = Cell::new(false);
        let guard = || {
            let result = check();
            if result.is_err() {
                revoked.set(true);
            }
            result
        };
        match one(src, &guard) {
            Ok(result) => {
                out.add(result);
                if !matches!(result, ResultItem::Complete | ResultItem::Failed) {
                    break;
                }
            }
            Err(_) if revoked.get() => {
                out.cancelled = true;
                break;
            }
            Err(_) => {
                out.add(ResultItem::Failed);
                break;
            }
        }
    }
    out
}
