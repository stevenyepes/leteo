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
        .invoke_handler(tauri::generate_handler![
            commands::app_info::get_app_info,
            commands::run::build_plan,
            commands::run::preflight,
            commands::run::start_run,
            commands::run::stop_run,
            commands::scan::start_scan,
            commands::scan::cancel_scan,
            commands::scan::rescan_category,
            commands::scan::load_cached_scan,
            commands::volumes::list_volumes,
        ])
        .run(tauri::generate_context!());

    if let Err(e) = result {
        eprintln!("error while running leteo: {e}");
        std::process::exit(1);
    }
}
