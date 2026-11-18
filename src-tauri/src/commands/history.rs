use std::path::Path;

use leteo_core::domain::{AuditEntry, RunRecord, AUDIT_LOG, AUDIT_LOG_ROTATED};
use tauri::{AppHandle, Manager};

use crate::adapters::{audit_log, run_history};

/// Lists the finished Runs recorded in the history under `app_data_dir()`,
/// newest first. Read-only: nothing is created or written. A missing history
/// file is an empty list, and a line that cannot be read back is skipped.
///
/// The read and parse run on a blocking thread, so a long history does not
/// hold up the event loop.
///
/// Returns an error when the data dir cannot be resolved, or the history file
/// exists but cannot be opened or read.
#[tauri::command]
pub async fn list_runs(app: AppHandle) -> Result<Vec<RunRecord>, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || run_history::list(&dir).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// Lists the privileged actions the helper recorded in its audit log and the
/// one rotated copy, newest first. Read-only. A missing file is an empty list,
/// and a line that cannot be read back is skipped.
///
/// It takes no path: the files are fixed by `leteo-core`, because a path
/// argument over IPC would let any webview script read an arbitrary file.
///
/// Returns an error when either file exists but cannot be opened or read.
#[tauri::command]
pub async fn list_privileged_actions() -> Result<Vec<AuditEntry>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        audit_log::list(Path::new(AUDIT_LOG), Path::new(AUDIT_LOG_ROTATED))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
