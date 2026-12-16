//! Leteo's Tauri shell: registers commands and starts the app.

mod adapters;
mod commands;
#[cfg(target_os = "linux")]
mod gpu_env;

/// Builds and runs the Tauri application.
///
/// A startup failure is printed to stderr and the process exits non-zero,
/// rather than panicking.
pub fn run() {
    #[cfg(target_os = "linux")]
    gpu_env::configure();

    let result = tauri::Builder::default()
        .manage(adapters::run::RunSession::default())
        .manage(adapters::scan::ScanSession::default())
        .manage(adapters::settings_store::SettingsLock::default())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::app_info::get_app_info,
            commands::history::list_runs,
            commands::history::list_privileged_actions,
            commands::remembered::load_remembered_choices,
            commands::remembered::save_remembered_choices,
            commands::remembered::forget_remembered_choices,
            commands::run::build_plan,
            commands::run::preflight,
            commands::run::start_run,
            commands::run::stop_run,
            commands::run::answer_gate,
            commands::scan::start_scan,
            commands::scan::cancel_scan,
            commands::scan::rescan_category,
            commands::scan::load_cached_scan,
            commands::settings::get_settings,
            commands::settings::add_protected_path,
            commands::settings::remove_protected_path,
            commands::settings::add_excluded_path,
            commands::settings::remove_excluded_path,
            commands::settings::add_agent_checkout_root,
            commands::settings::remove_agent_checkout_root,
            commands::settings::set_volume_ignored,
            commands::settings::set_detector_enabled,
            commands::settings::set_stale_after_days,
            commands::settings::set_scan_stale_after_hours,
            commands::settings::list_detectors,
            commands::snapshots::list_snapshots,
            commands::snapshots::snapshot_listing_gate,
            commands::steam::steam_installed,
            commands::volumes::list_volumes,
            commands::volumes::move_targets,
        ])
        .run(tauri::generate_context!());

    if let Err(e) = result {
        eprintln!("error while running leteo: {e}");
        std::process::exit(1);
    }
}
