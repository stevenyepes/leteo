use leteo_core::domain::{ListingGate, SnapshotsOutcome};
use tauri::State;

use crate::adapters::run::RunSession;
use crate::adapters::scan::ScanSession;
use crate::adapters::snapshots;

/// Lists the machine's snapshots through the query Gate and, for snapper,
/// puts them into the last Scan as the Snapshots Category. The ops it
/// launches are fixed in Rust; the webview chooses none of them. Nothing is
/// deleted.
///
/// Refused while a Run, Scan or other listing holds a busy slot, and with no
/// stored Scan. Waits on `pkexec`, so it runs on a blocking thread and no
/// async worker waits on it.
#[tauri::command]
pub async fn list_snapshots(
    runs: State<'_, RunSession>,
    scans: State<'_, ScanSession>,
) -> Result<SnapshotsOutcome, String> {
    let runs = runs.inner().clone();
    let scans = scans.inner().clone();
    tauri::async_runtime::spawn_blocking(move || snapshots::list_snapshots(&runs, &scans))
        .await
        .map_err(|e| e.to_string())?
}

/// What the List snapshots Gate runs as root, for its card: the launch and
/// every op one [`list_snapshots`] may launch, in order. Nothing is run.
#[tauri::command]
pub fn snapshot_listing_gate() -> Result<ListingGate, String> {
    Ok(snapshots::listing_gate())
}
