use leteo_core::domain::RememberedChoice;
use tauri::{AppHandle, Manager};

use crate::adapters::remembered_choices;

/// Reads the remembered choices about emerald Items under `app_data_dir()`,
/// bounded as of now. A missing or unusable file is an empty list, never an
/// error. The file holds no Safety: the webview applies a choice only to an
/// Item that is emerald in the Scan it seeds.
///
/// Returns an error only when the data dir cannot be resolved.
#[tauri::command]
pub async fn load_remembered_choices(app: AppHandle) -> Result<Vec<RememberedChoice>, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        remembered_choices::load(&dir, remembered_choices::now_secs())
    })
    .await
    .map_err(|e| e.to_string())
}

/// Replaces the remembered choices under `app_data_dir()` with `choices`,
/// bounded as of now, atomically.
///
/// Returns an error when the data dir cannot be resolved or the file cannot
/// be written; the old file is then left as it was.
#[tauri::command]
pub async fn save_remembered_choices(
    choices: Vec<RememberedChoice>,
    app: AppHandle,
) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        remembered_choices::store(&dir, choices, remembered_choices::now_secs())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Forgets every remembered choice by writing an empty list under
/// `app_data_dir()`. Only this file changes; no file is deleted.
///
/// Returns an error when the data dir cannot be resolved or the file cannot
/// be written.
#[tauri::command]
pub async fn forget_remembered_choices(app: AppHandle) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        remembered_choices::store(&dir, Vec::new(), remembered_choices::now_secs())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
