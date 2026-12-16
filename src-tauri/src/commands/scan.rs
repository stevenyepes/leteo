use leteo_core::domain::{RescanOutcome, ScanOutcome, ScanProgress};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use crate::adapters::scan::{self, ScanSession};
use crate::adapters::{scan_cache, settings_store};

/// Scans the Volume whose UUID is `volume_id` with the settings in
/// `app_config_dir()`, sending its progress, early findings included, on
/// `on_progress`. Settings that
/// cannot be read fail the Scan, never fall back to the defaults, so a
/// protected path is never lost. A completed report is kept for `rescan_category` and
/// written to the scan cache under `app_cache_dir()`. A cache that cannot be
/// written is logged and skipped: it never fails the Scan.
///
/// The busy slot is taken before the walk moves to a blocking thread, so a
/// `cancel_scan` sent in between stops it, and a second start is refused at
/// once. The walk runs on that thread, so no async worker waits on it. A
/// progress message that cannot be sent is dropped: it never fails the Scan.
#[tauri::command]
pub async fn start_scan(
    volume_id: String,
    on_progress: Channel<ScanProgress>,
    session: State<'_, ScanSession>,
    app: AppHandle,
) -> Result<ScanOutcome, String> {
    let session = session.inner().clone();
    let run = session.begin().map_err(|e| e.to_string())?;
    let config_dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let cache_dir = app
        .path()
        .app_cache_dir()
        .inspect_err(|e| eprintln!("[leteo] scan cache not written: {e}"))
        .ok();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = settings_store::load(&config_dir).map_err(|e| e.to_string())?;
        scan::run_scan(&session, run, &volume_id, &settings, &mut |p| {
            let _ = on_progress.send(p);
        })
        .inspect(|outcome| {
            let Some(dir) = cache_dir else { return };
            if let Err(e) = scan_cache::store(&dir, outcome) {
                eprintln!("[leteo] scan cache not written: {e}");
            }
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Reads the cached last Scan of the Volume whose UUID is `volume_id`, as
/// `{ report, staleAfterSecs, staleAfterDays }`, both thresholds from the
/// current settings in `app_config_dir()`, so the webview can recompute the
/// cached pre-selection with today's `staleAfterDays`. A missing or unreadable cache is `None`: the Overview
/// then opens empty, as before any Scan.
///
/// The reads and parses run on a blocking thread, so a large report does not
/// hold up the event loop at startup.
///
/// Returns an error when the cache or config dir cannot be resolved, or the
/// settings cannot be read.
#[tauri::command]
pub async fn load_cached_scan(
    volume_id: String,
    app: AppHandle,
) -> Result<Option<serde_json::Value>, String> {
    let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    let config_dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let settings = settings_store::load(&config_dir).map_err(|e| e.to_string())?;
        Ok(scan_cache::load(
            &dir,
            &volume_id,
            settings.scan_stale_after_secs(),
            settings.stale_after_days,
        )
        .map(serde_json::Value::from))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Signals the running Scan or rescan to stop. Returns `false` when none
/// runs, including while a Run or a snapshot listing holds the busy slot.
#[tauri::command]
pub fn cancel_scan(session: State<'_, ScanSession>) -> Result<bool, String> {
    Ok(session.cancel())
}

/// Rescans the Category `category_id` over the last Scan, sending its
/// progress on `on_progress`, and swaps the result into the kept report.
///
/// Takes the busy slot first, reads the settings fresh, runs on a blocking
/// thread and drops unsendable progress, as `start_scan` does; settings that
/// cannot be read fail the rescan.
#[tauri::command]
pub async fn rescan_category(
    category_id: String,
    on_progress: Channel<ScanProgress>,
    session: State<'_, ScanSession>,
    app: AppHandle,
) -> Result<RescanOutcome, String> {
    let session = session.inner().clone();
    let run = session.begin().map_err(|e| e.to_string())?;
    let config_dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let settings = settings_store::load(&config_dir).map_err(|e| e.to_string())?;
        scan::run_rescan(&session, run, &category_id, &settings, &mut |p| {
            let _ = on_progress.send(p);
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
