use leteo_core::domain::Volume;

use crate::adapters;

/// Lists the Volumes mounted on this machine, with their sizes, mounts, LUKS
/// flag and whether one holds the user's home.
///
/// Runs on a worker thread, not the main one, because it waits on `findmnt`
/// and `lsblk`.
#[tauri::command(async)]
pub fn list_volumes() -> Result<Vec<Volume>, String> {
    adapters::volumes::detect().map_err(|e| e.to_string())
}
