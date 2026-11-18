use std::path::PathBuf;

use leteo_core::domain::{
    Fingerprint, GateDecision, MovePath, Plan, RunEvent, RunReport, StepId, StepPreflight,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use crate::adapters::run::{self, RunError, RunSession};
use crate::adapters::scan::ScanSession;
use crate::adapters::settings_store;

/// The Plan that removes the Items at the `selection` paths and moves those
/// of `moves`, each `{ path, targetDir }`, in the last Scan: the Steps the
/// user reviews and the fingerprint a Run is checked against. Nothing runs
/// and nothing is deleted. Built on a blocking thread, so no async worker
/// waits on it.
#[tauri::command]
pub async fn build_plan(
    selection: Vec<String>,
    moves: Vec<MovePath>,
    scans: State<'_, ScanSession>,
) -> Result<Plan, String> {
    let selection: Vec<PathBuf> = selection.into_iter().map(PathBuf::from).collect();
    let scans = scans.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        run::plan_for_selection(&scans, &selection, &moves).map(|(_, plan)| plan)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// The preflight of every Step of the Plan for the `selection` paths and
/// the `moves` in the last Scan, refused unless that Plan's fingerprint is
/// `reviewed_fingerprint`. A dry run: nothing runs and nothing is deleted.
/// It reads the settings in `app_config_dir()` afresh for the user's
/// protected paths, and the disk and `/proc`, on a blocking thread, so no
/// async worker waits on it. Settings that cannot be read fail it closed.
#[tauri::command]
pub async fn preflight(
    selection: Vec<String>,
    moves: Vec<MovePath>,
    reviewed_fingerprint: String,
    scans: State<'_, ScanSession>,
    app: AppHandle,
) -> Result<Vec<StepPreflight>, String> {
    let reviewed = parse_fingerprint(&reviewed_fingerprint)?;
    let selection: Vec<PathBuf> = selection.into_iter().map(PathBuf::from).collect();
    let config_dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let scans = scans.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = settings_store::load(&config_dir).map_err(|e| e.to_string())?;
        run::preflight_selection(
            &scans,
            &selection,
            &moves,
            reviewed,
            &settings.protected_paths,
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Runs the Plan for the `selection` paths and the `moves` in the last
/// Scan, refused unless that Plan's fingerprint is `reviewed_fingerprint`,
/// sending each Step's start, output lines and end on `on_event`.
///
/// The Run's busy slot and the Scan's are taken before the Run moves to a
/// blocking thread, so a second start, or one while a Scan runs, is refused
/// at once, and no Scan starts until the Run returns. An event that cannot
/// be sent is dropped: it never fails the Run.
///
/// On btrfs it resolves only after the settle wait that follows the last
/// Step, up to the commit interval plus 10 s, with `settling` events sent
/// meanwhile (D275); the Run holds both busy slots until then, and
/// `stop_run` ends the wait.
///
/// With `approve_gates`, the user approved every gated Step on the Review
/// sheet, so each one launches pkexec without waiting on its Gate card,
/// until a polkit dialog is dismissed or denied (D285). It carries only a
/// yes or no: what runs as root still comes from the reviewed Plan.
///
/// The user's protected paths are read afresh from the settings in
/// `app_config_dir()` on the blocking thread, never taken from the Scan;
/// settings that cannot be read refuse the Run before any Step starts.
///
/// Every finished Run is recorded in the history under `app_data_dir()`.
/// A data dir that cannot be resolved, or a line that cannot be written, is
/// logged in one line: the Run goes on unrecorded, never refused.
#[allow(
    clippy::too_many_arguments,
    reason = "a Tauri command's IPC arguments are its parameters, and Tauri injects its state ones"
)]
#[tauri::command]
pub async fn start_run(
    selection: Vec<String>,
    moves: Vec<MovePath>,
    reviewed_fingerprint: String,
    approve_gates: bool,
    on_event: Channel<RunEvent>,
    runs: State<'_, RunSession>,
    scans: State<'_, ScanSession>,
    app: AppHandle,
) -> Result<RunReport, String> {
    let reviewed = parse_fingerprint(&reviewed_fingerprint)?;
    let selection: Vec<PathBuf> = selection.into_iter().map(PathBuf::from).collect();
    let config_dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let data_dir = match app.path().app_data_dir() {
        Ok(dir) => Some(dir),
        Err(e) => {
            eprintln!("[leteo] run history dir not resolved, the Run is not recorded: {e}");
            None
        }
    };
    let run = runs.begin(&scans).map_err(|e| e.to_string())?;
    if approve_gates {
        run.gate().approve_all();
    }
    let scans = scans.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = settings_store::load(&config_dir).map_err(|e| e.to_string())?;
        run::start(
            run,
            &scans,
            &selection,
            &moves,
            reviewed,
            &settings.protected_paths,
            data_dir.as_deref(),
            &mut |event| {
                let _ = on_event.send(event);
            },
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Asks the running Run to stop: its running Step's process group is sent
/// SIGTERM, then SIGKILL if it outlives the grace, and the Steps after it
/// are not run. A Gate still waiting for its answer is not run either. A
/// Gate already launched is never signalled, since it runs as root: the Run
/// waits for it to exit and keeps its real outcome, and only the Steps
/// after it are not run. Returns at once, `false` when no Run is running.
/// Never cancels a Scan.
#[tauri::command]
pub fn stop_run(runs: State<'_, RunSession>) -> Result<bool, String> {
    Ok(runs.stop())
}

/// Answers the Gate `step` the running Run waits on with `decision`.
/// Returns at once: `true` when the answer was accepted, `false` when no
/// Run waits on `step`, a Stop is pending, or it was already answered. A
/// Gate whose helper is not installed never waits, so it takes no answer.
/// Only a Step id and a decision cross the IPC: what the Gate runs is never
/// taken from the webview.
#[tauri::command]
pub fn answer_gate(
    step: u32,
    decision: GateDecision,
    runs: State<'_, RunSession>,
) -> Result<bool, String> {
    let step = parse_step(step)?;
    Ok(runs.answer_gate(step, decision))
}

/// The Step id the webview sent.
fn parse_step(step: u32) -> Result<StepId, String> {
    serde_json::from_value(step.into()).map_err(|e| e.to_string())
}

/// The reviewed fingerprint the webview sent.
fn parse_fingerprint(reviewed: &str) -> Result<Fingerprint, String> {
    reviewed
        .parse()
        .map_err(|e| RunError::BadFingerprint(e).to_string())
}
