use leteo_core::domain::AppInfo;

/// Reports facts about the running application.
///
/// The version comes from the package info Tauri resolved at build time, so a
/// release-time config override shows up at runtime.
#[tauri::command]
pub fn get_app_info(app: tauri::AppHandle) -> Result<AppInfo, String> {
    Ok(AppInfo::new(app.package_info().version.to_string()))
}
