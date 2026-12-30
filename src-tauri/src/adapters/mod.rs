//! Adapters that touch the outside world: they run processes, read the
//! environment or keep files on disk, and hand what they got to `leteo_core`.
//!
//! Pure adapters (parsers, formatters) live in `leteo_core::adapters`, never
//! here (D5). An adapter in this module runs a tool with a fixed argv and
//! passes its text on unparsed.
//!
//! - [`atomic_file`]: replaces a file through a synced temp file and a rename.
//! - [`audit_log`]: reads the privileged helper's audit log and its rotated
//!   copy, skipping lines it cannot read back.
//! - [`df`]: runs `df` on each touched mount point to read the bytes
//!   available there.
//! - [`process`]: runs one tool with a deadline and a cancel flag, no shell.
//! - [`remembered_choices`]: keeps the remembered emerald choices in
//!   `remembered-choices.json`, written atomically; a file that cannot be read
//!   is no choices.
//! - [`run`]: rebuilds the Plan of the selected Items from the stored Scan,
//!   preflights its Steps and runs them.
//! - [`run_history`]: keeps one JSON line per finished Run, appended and synced.
//! - [`scan`]: walks a Volume and gathers the evidence `leteo_core` classifies.
//! - [`scan_cache`]: keeps the last completed Scan of each Volume on disk,
//!   written atomically.
//! - [`settings_store`]: keeps the user's Settings in `settings.json`, written
//!   atomically; a file that cannot be read fails closed.
//! - [`snapper`]: lists snapper's configs directory to tell whether it is set up.
//! - [`snapshots`]: lists the snapshots through the query Gate and puts
//!   snapper's into the last Scan.
//! - [`steam`]: looks on `PATH` and in the Flatpak app directories to tell
//!   whether Steam is installed.
//! - [`tool_env`]: the variables a tool must not inherit, or it would act on
//!   another tree than the one shown.
//! - [`volumes`]: runs `findmnt` and `lsblk` to detect the machine's Volumes.

pub mod atomic_file;
pub mod audit_log;
pub mod df;
pub mod process;
pub mod remembered_choices;
pub mod run;
pub mod run_history;
pub mod scan;
pub mod scan_cache;
pub mod settings_store;
pub mod snapper;
pub mod snapshots;
pub mod steam;
pub mod tool_env;
pub mod volumes;
pub mod worktrees;

#[cfg(test)]
mod tests {
    use leteo_core::detectors::cache_remainder::OWN_CACHE;

    /// The cache directory the remainder never offers is the one the webview
    /// writes, named by the app's identifier.
    #[test]
    fn own_cache_is_the_app_identifier() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], OWN_CACHE);
    }
}
