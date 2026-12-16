//! Tauri command handlers.
//!
//! This layer is thin: each command maps IPC arguments to `leteo_core` calls
//! and maps the results back. No business logic lives here.

pub mod app_info;
pub mod history;
pub mod remembered;
pub mod run;
pub mod scan;
pub mod settings;
pub mod snapshots;
pub mod steam;
pub mod volumes;
