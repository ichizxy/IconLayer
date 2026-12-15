//! File command policy. The host supplies observations, grants and effects.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod clipboard;
pub mod completion;
pub mod drag;
pub mod erase;
pub mod history;
pub mod menu;
pub mod names;
pub mod paste;
