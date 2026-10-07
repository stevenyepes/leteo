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
        .invoke_handler(tauri::generate_handler![
            commands::app_info::get_app_info,
            commands::volumes::list_volumes,
        ])
        .run(tauri::generate_context!());

    if let Err(e) = result {
        eprintln!("error while running leteo: {e}");
        std::process::exit(1);
    }
}
