//! The user's settings: read them, change one entry at a time, and list the
//! detectors a user can turn off.
//!
//! Each command that touches `settings.json` under `app_config_dir()` runs on
//! a blocking thread. Every change holds the [`SettingsLock`] across
//! load → change → store, and returns the whole new settings. No command takes
//! a whole `Settings` or a protected-path list.

use leteo_core::detectors::{self, DetectorInfo};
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

/// Excludes `path`, which must be absolute but need not exist, from Scans and
/// returns the new settings.
#[tauri::command]
pub async fn add_excluded_path(
    path: String,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::add_excluded_path_in(&dir, &path)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Stops excluding `path` and returns the new settings.
#[tauri::command]
pub async fn remove_excluded_path(
    path: String,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::remove_excluded_path_in(&dir, &path)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Adds `root`, which starts with `/` or `~/`, to the agent checkout roots and
/// returns the new settings.
#[tauri::command]
pub async fn add_agent_checkout_root(
    root: String,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::add_agent_checkout_root_in(&dir, &root)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Removes `root` from the agent checkout roots and returns the new settings.
#[tauri::command]
pub async fn remove_agent_checkout_root(
    root: String,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::remove_agent_checkout_root_in(&dir, &root)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Ignores the Volume `uuid` when `ignored`, or stops ignoring it, and returns
/// the new settings.
#[tauri::command]
pub async fn set_volume_ignored(
    uuid: String,
    ignored: bool,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::set_volume_ignored_in(&dir, &uuid, ignored)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Enables or disables the detector `id` and returns the new settings.
#[tauri::command]
pub async fn set_detector_enabled(
    id: String,
    enabled: bool,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::set_detector_enabled_in(&dir, &id, enabled)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Sets the days after which a regenerable Item counts as stale and returns
/// the new settings.
#[tauri::command]
pub async fn set_stale_after_days(
    days: u32,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::set_stale_after_days_in(&dir, days)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Sets the hours after which a cached Scan is shown as stale and returns the
/// new settings.
#[tauri::command]
pub async fn set_scan_stale_after_hours(
    hours: u32,
    lock: State<'_, SettingsLock>,
    app: AppHandle,
) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let lock = lock.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _held = lock.hold();
        settings_store::set_scan_stale_after_hours_in(&dir, hours)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Lists every detector the user can turn off, with its id, label, Category
/// and safety.
#[tauri::command]
pub fn list_detectors() -> Result<Vec<DetectorInfo>, String> {
    Ok(detectors::detector_infos())
}
