//! The user's settings: read them, and add or remove a protected path.
//!
//! Each command runs on a blocking thread, since it reads and writes
//! `settings.json` under `app_config_dir()`. Add and remove hold the
//! [`SettingsLock`] across load → change → store.

use leteo_core::domain::Settings;
use tauri::{AppHandle, Manager, State};

use crate::adapters::settings_store::{self, SettingsLock};

/// Reads the settings. A missing file gives the defaults; a corrupt one is an
/// error and is left as it was.
#[tauri::command]
pub async fn get_settings(app: AppHandle) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || settings_store::load(&dir))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

/// Protects `path`, which must be absolute and exist, and returns the new
/// settings.
#[tauri::command]
pub async fn add_protected_path(
    path: String,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::add_protected_path_in(&dir, &path)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Stops protecting `path` and returns the new settings.
#[tauri::command]
pub async fn remove_protected_path(
    path: String,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::remove_protected_path_in(&dir, &path)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
