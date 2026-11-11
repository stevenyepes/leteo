use std::path::PathBuf;

use leteo_core::domain::{self, MoveTarget, Volume};
use tauri::State;

use crate::adapters;
use crate::adapters::scan::{ScanError, ScanSession};

/// Lists the Volumes mounted on this machine, with their sizes, mounts, LUKS
/// flag and whether one holds the user's home.
///
/// Runs on a worker thread, not the main one, because it waits on `findmnt`
/// and `lsblk`.
#[tauri::command(async)]
pub fn list_volumes() -> Result<Vec<Volume>, String> {
    adapters::volumes::detect().map_err(|e| e.to_string())
}

/// The Volumes the Item at `path` in the last Scan could be moved to, each
/// with whether it fits there, as `leteo_core`'s `move_targets` rules them
/// (D265, D266). Refused with no stored Scan, or when `path` names no one
/// Item of it. Nothing is moved.
///
/// Runs on a worker thread, not the main one, because it waits on `findmnt`
/// and `lsblk`.
#[tauri::command(async)]
pub fn move_targets(
    path: String,
    scans: State<'_, ScanSession>,
) -> Result<Vec<MoveTarget>, String> {
    let path = PathBuf::from(path);
    let (scanned_uuid, needed) = scans
        .read_last(|last| {
            last.item_size(&path)
                .map(|size| (last.volume.uuid.clone(), size))
        })
        .ok_or_else(|| ScanError::NoPreviousScan.to_string())?
        .map_err(|e| e.to_string())?;
    let volumes = adapters::volumes::detect().map_err(|e| e.to_string())?;
    Ok(domain::move_targets(&volumes, &scanned_uuid, needed))
}
