//! Host adapters for the platform-independent desktop model.
pub use desktop_core::model::*;

#[path = "model/store.rs"]
mod store;
pub use store::LayoutStore;

#[cfg(test)]
mod native_tests;
