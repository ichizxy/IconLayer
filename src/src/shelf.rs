//! Platform storage for logical containers.
pub(crate) use desktop_core::shelf::*;

mod store;
pub(crate) use store::Store;

#[cfg(test)]
mod tests;
