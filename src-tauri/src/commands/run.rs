use std::path::PathBuf;

use leteo_core::domain::{Fingerprint, Plan, RunEvent, RunReport, StepPreflight};
use tauri::ipc::Channel;
use tauri::State;

use crate::adapters::run::{self, RunError, RunSession};
use crate::adapters::scan::ScanSession;

/// The Plan that removes the Items at the `selection` paths in the last
/// Scan: the Steps the user reviews and the fingerprint a Run is checked
/// against. Nothing runs and nothing is deleted. Built on a blocking thread,
/// so no async worker waits on it.
#[tauri::command]
pub async fn build_plan(
    selection: Vec<String>,
    scans: State<'_, ScanSession>,
) -> Result<Plan, String> {
    let selection: Vec<PathBuf> = selection.into_iter().map(PathBuf::from).collect();
    let scans = scans.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        run::plan_for_selection(&scans, &selection).map(|(_, plan)| plan)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// The preflight of every Step of the Plan for the `selection` paths in the
/// last Scan, refused unless that Plan's fingerprint is
/// `reviewed_fingerprint`. A dry run: nothing runs and nothing is deleted.
/// It reads the disk and `/proc` on a blocking thread, so no async worker
/// waits on it.
#[tauri::command]
pub async fn preflight(
    selection: Vec<String>,
    reviewed_fingerprint: String,
    scans: State<'_, ScanSession>,
) -> Result<Vec<StepPreflight>, String> {
    let reviewed = parse_fingerprint(&reviewed_fingerprint)?;
    let selection: Vec<PathBuf> = selection.into_iter().map(PathBuf::from).collect();
    let scans = scans.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        run::preflight_selection(&scans, &selection, reviewed)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Runs the Plan for the `selection` paths in the last Scan, refused unless
/// that Plan's fingerprint is `reviewed_fingerprint`, sending each Step's
/// start, output lines and end on `on_event`.
///
/// The Run's busy slot and the Scan's are taken before the Run moves to a
/// blocking thread, so a second start, or one while a Scan runs, is refused
/// at once, and no Scan starts until the Run returns. An event that cannot
/// be sent is dropped: it never fails the Run.
#[tauri::command]
pub async fn start_run(
    selection: Vec<String>,
    reviewed_fingerprint: String,
    on_event: Channel<RunEvent>,
    runs: State<'_, RunSession>,
    scans: State<'_, ScanSession>,
) -> Result<RunReport, String> {
    let reviewed = parse_fingerprint(&reviewed_fingerprint)?;
    let selection: Vec<PathBuf> = selection.into_iter().map(PathBuf::from).collect();
    let run = runs.begin(&scans).map_err(|e| e.to_string())?;
    let scans = scans.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        run::start(run, &scans, &selection, reviewed, &mut |event| {
            let _ = on_event.send(event);
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Asks the running Run to stop: its running Step's process group is sent
/// SIGTERM, then SIGKILL if it outlives the grace, and the Steps after it
/// are not run. Returns at once, `false` when no Run is running. Never
/// cancels a Scan.
#[tauri::command]
pub fn stop_run(runs: State<'_, RunSession>) -> Result<bool, String> {
    Ok(runs.stop())
}

/// The reviewed fingerprint the webview sent.
fn parse_fingerprint(reviewed: &str) -> Result<Fingerprint, String> {
    reviewed
        .parse()
        .map_err(|e| RunError::BadFingerprint(e).to_string())
}
