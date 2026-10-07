use leteo_core::domain::{RescanOutcome, ScanOutcome, ScanProgress};
use tauri::ipc::Channel;
use tauri::State;

use crate::adapters::scan::{self, ScanSession};

/// Scans the Volume whose UUID is `volume_id`, sending its progress on
/// `on_progress`. A completed report is kept for `rescan_category`.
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
) -> Result<ScanOutcome, String> {
    let session = session.inner().clone();
    let run = session.begin().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        scan::run_scan(&session, run, &volume_id, &mut |p| {
            let _ = on_progress.send(p);
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Signals the running Scan or rescan to stop. Returns `false` when nothing
/// runs.
#[tauri::command]
pub fn cancel_scan(session: State<'_, ScanSession>) -> Result<bool, String> {
    Ok(session.cancel())
}

/// Rescans the Category `category_id` over the last Scan, sending its
/// progress on `on_progress`, and swaps the result into the kept report.
///
/// Takes the busy slot first, runs on a blocking thread and drops unsendable
/// progress, as `start_scan` does.
#[tauri::command]
pub async fn rescan_category(
    category_id: String,
    on_progress: Channel<ScanProgress>,
    session: State<'_, ScanSession>,
) -> Result<RescanOutcome, String> {
    let session = session.inner().clone();
    let run = session.begin().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        scan::run_rescan(&session, run, &category_id, &mut |p| {
            let _ = on_progress.send(p);
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
