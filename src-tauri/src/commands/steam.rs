use crate::adapters::steam;

/// Whether Steam is installed, so game rows can hand off to it. Read-only:
/// nothing is run and no Steam file is read.
#[tauri::command]
pub fn steam_installed() -> Result<bool, String> {
    Ok(steam::installed())
}
