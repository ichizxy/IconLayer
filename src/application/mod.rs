pub mod background_job;
pub mod backup_worker;
pub mod box_session;
pub mod desktop_session;
pub mod desktop_toggle;
pub mod drag_drop;
pub mod folder_drag;
pub mod history;
pub mod icon_cache;
pub mod image_cache;
pub mod images;
pub mod ports;
pub mod rule_editor;
pub mod shell_worker;
pub mod themes;
pub mod workspace;

pub type AppResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
