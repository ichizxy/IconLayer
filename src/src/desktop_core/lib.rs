//! Desktop interaction and layout in physical pixels. The host supplies
//! snapshots, measurements, and storage; this crate never touches the OS.
#![forbid(unsafe_code)]

pub use icon_kernel::{command, refresh};

pub mod artwork;
pub mod image_schedule;
pub mod model;
pub mod screens;
pub mod shelf;
pub mod supervision;
pub mod text;

type AppResult<T> = Result<T, String>;
