//! Keeps the user's [`Settings`] on disk, in `<dir>/settings.json`.
//!
//! A missing file is [`Settings::default()`]. A file that is there but cannot
//! be read or parsed, or holds a protected or excluded path that is not
//! absolute or contains `..`, is an error, never the defaults, and it is never
//! rewritten by a load: the protected paths it may hold must not silently
//! become an empty list, or an entry that matches nothing (fail closed).
//!
//! A write replaces the file through [`atomic_file::replace`], so a crash
//! leaves either the old settings or the new ones, and a path already at the
//! temp name — a symlink included — is never followed. The directory is
//! created with mode 0700 and the file with 0600.
//!
//! [`add_protected_path_in`], [`remove_protected_path_in`] and the other
//! `*_in` helpers each load, change and store the file; the caller holds a [`SettingsLock`] across the
//! call so two changes in this process never overwrite each other.

use std::fmt;
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use leteo_core::detectors::detector_ids;
use leteo_core::domain::{
    AgentRootError, DetectorIdError, ExcludedPathError, ProtectedPathError, Settings,
    ThresholdError, VolumeIdError,
};

use super::atomic_file;

/// The settings file under the config dir.
const FILE_NAME: &str = "settings.json";

/// Why the settings file could not be loaded.
#[derive(Debug)]
pub enum SettingsStoreError {
    /// The file is there but could not be read.
    Read {
        /// The settings file.
        path: PathBuf,
        /// The read error.
        source: io::Error,
    },
    /// The file was read but is not valid settings JSON.
    Parse {
        /// The settings file.
        path: PathBuf,
        /// The parse error.
        source: serde_json::Error,
    },
    /// The file parsed, but a protected or excluded path in it was refused by
    /// [`Settings::checked_protected_paths`] or
    /// [`Settings::checked_excluded_paths`].
    Invalid {
        /// The settings file.
        path: PathBuf,
        /// The refused entry.
        source: InvalidEntry,
    },
}

/// A stored entry refused when the settings file is loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvalidEntry {
    /// A protected path, refused by [`Settings::checked_protected_paths`].
    Protected(ProtectedPathError),
    /// An excluded path, refused by [`Settings::checked_excluded_paths`].
    Excluded(ExcludedPathError),
}

impl fmt::Display for InvalidEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protected(e) => e.fmt(f),
            Self::Excluded(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for InvalidEntry {}

impl fmt::Display for SettingsStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => {
                write!(f, "could not read settings {}: {source}", path.display())
            }
            Self::Parse { path, source } => {
                write!(f, "settings {} are not valid: {source}", path.display())
            }
            Self::Invalid { path, source } => {
                write!(f, "settings {} are not valid: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for SettingsStoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { source, .. } => Some(source),
            Self::Parse { source, .. } => Some(source),
            Self::Invalid {
                source: InvalidEntry::Protected(e),
                ..
            } => Some(e),
            Self::Invalid {
                source: InvalidEntry::Excluded(e),
                ..
            } => Some(e),
        }
    }
}

/// Where the settings file lives under `dir`.
pub fn settings_path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Reads the settings in `<dir>/settings.json`, or [`Settings::default()`]
/// when there is no such file. The protected and excluded paths come back
/// normalised by [`Settings::checked_protected_paths`] and
/// [`Settings::checked_excluded_paths`]; the file itself is not rewritten.
///
/// # Errors
///
/// [`SettingsStoreError`] naming the file when it is there but cannot be read
/// or parsed, or holds a protected or excluded path that is empty, relative
/// or contains `..`, or an excluded path that is `/`. The file is left as it
/// was.
pub fn load(dir: &Path) -> Result<Settings, SettingsStoreError> {
    let path = settings_path(dir);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(source) => return Err(SettingsStoreError::Read { path, source }),
    };
    let settings: Settings = match serde_json::from_slice(&bytes) {
        Ok(settings) => settings,
        Err(source) => return Err(SettingsStoreError::Parse { path, source }),
    };
    let settings = match settings.checked_protected_paths() {
        Ok(settings) => settings,
        Err(e) => {
            let source = InvalidEntry::Protected(e);
            return Err(SettingsStoreError::Invalid { path, source });
        }
    };
    settings
        .checked_excluded_paths()
        .map_err(|e| SettingsStoreError::Invalid {
            path,
            source: InvalidEntry::Excluded(e),
        })
}

/// Writes `settings` as `<dir>/settings.json`, replacing the file atomically.
/// `dir` is created, private to the user, when it is missing.
///
/// # Errors
///
/// Any error creating `dir`, writing or syncing the temp file, or renaming
/// it. The temp file is removed after a failure and the old file is kept.
pub fn store(dir: &Path, settings: &Settings) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    atomic_file::replace(&settings_path(dir), |out| {
        serde_json::to_writer(out, settings).map_err(io::Error::from)
    })
}

/// Whether anything is at `path`, without following a final symlink: a
/// dangling symlink exists.
pub fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Why a setting could not be changed. The settings file is left as it was.
#[derive(Debug)]
pub enum SettingsUpdateError {
    /// The settings file could not be loaded.
    Load(SettingsStoreError),
    /// The typed protected path was refused by [`Settings`].
    Invalid(ProtectedPathError),
    /// Nothing is at the path to protect.
    Missing(PathBuf),
    /// The typed excluded path was refused by [`Settings`].
    Excluded(ExcludedPathError),
    /// The typed agent checkout root was refused by [`Settings`].
    AgentRoot(AgentRootError),
    /// The Volume id was refused by [`Settings`].
    Volume(VolumeIdError),
    /// The detector id was refused by [`Settings`].
    Detector(DetectorIdError),
    /// The threshold was refused by [`Settings`].
    Threshold(ThresholdError),
    /// The changed settings could not be written.
    Write(io::Error),
}

impl fmt::Display for SettingsUpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(e) => e.fmt(f),
            Self::Invalid(e) => e.fmt(f),
            Self::Missing(path) => write!(f, "{} does not exist", path.display()),
            Self::Excluded(e) => e.fmt(f),
            Self::AgentRoot(e) => e.fmt(f),
            Self::Volume(e) => e.fmt(f),
            Self::Detector(e) => e.fmt(f),
            Self::Threshold(e) => e.fmt(f),
            Self::Write(e) => write!(f, "could not write settings: {e}"),
        }
    }
}

impl std::error::Error for SettingsUpdateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Missing(_) => None,
            Self::Load(e) => Some(e),
            Self::Invalid(e) => Some(e),
            Self::Excluded(e) => Some(e),
            Self::AgentRoot(e) => Some(e),
            Self::Volume(e) => Some(e),
            Self::Detector(e) => Some(e),
            Self::Threshold(e) => Some(e),
            Self::Write(e) => Some(e),
        }
    }
}

impl From<SettingsStoreError> for SettingsUpdateError {
    fn from(e: SettingsStoreError) -> Self {
        Self::Load(e)
    }
}

impl From<ProtectedPathError> for SettingsUpdateError {
    fn from(e: ProtectedPathError) -> Self {
        Self::Invalid(e)
    }
}

impl From<ExcludedPathError> for SettingsUpdateError {
    fn from(e: ExcludedPathError) -> Self {
        Self::Excluded(e)
    }
}

impl From<AgentRootError> for SettingsUpdateError {
    fn from(e: AgentRootError) -> Self {
        Self::AgentRoot(e)
    }
}

impl From<VolumeIdError> for SettingsUpdateError {
    fn from(e: VolumeIdError) -> Self {
        Self::Volume(e)
    }
}

impl From<DetectorIdError> for SettingsUpdateError {
    fn from(e: DetectorIdError) -> Self {
        Self::Detector(e)
    }
}

impl From<ThresholdError> for SettingsUpdateError {
    fn from(e: ThresholdError) -> Self {
        Self::Threshold(e)
    }
}

/// Serialises the changes to the settings file within this process. A clone
/// shares the lock, so a change can hold it on another thread.
#[derive(Debug, Default, Clone)]
pub struct SettingsLock(Arc<Mutex<()>>);

impl SettingsLock {
    /// Waits for the lock and holds it until the guard drops.
    ///
    /// A lock poisoned by a holder that panicked is taken anyway: it guards no
    /// data, and the file is consistent because every write is atomic.
    pub fn hold(&self) -> MutexGuard<'_, ()> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Adds `raw` to the protected paths in `<dir>/settings.json` and returns
/// the new settings. The entry is validated by
/// [`Settings::add_protected_path`], then must exist on disk.
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, the entry is
/// refused or missing, or the write fails. The file is then left as it was.
pub fn add_protected_path_in(dir: &Path, raw: &str) -> Result<Settings, SettingsUpdateError> {
    let mut settings = load(dir)?;
    let entry = settings.add_protected_path(raw)?;
    if !exists(&entry) {
        return Err(SettingsUpdateError::Missing(entry));
    }
    store(dir, &settings).map_err(SettingsUpdateError::Write)?;
    Ok(settings)
}

/// Removes `raw` from the protected paths in `<dir>/settings.json` and
/// returns the new settings. The entry need not exist on disk.
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, the entry is not
/// listed, or the write fails. The file is then left as it was.
pub fn remove_protected_path_in(dir: &Path, raw: &str) -> Result<Settings, SettingsUpdateError> {
    let mut settings = load(dir)?;
    settings.remove_protected_path(raw)?;
    store(dir, &settings).map_err(SettingsUpdateError::Write)?;
    Ok(settings)
}

/// Loads the settings in `dir`, applies `change` and stores the result,
/// which it returns. Nothing is written when either step fails.
fn change_in<E>(
    dir: &Path,
    change: impl FnOnce(&mut Settings) -> Result<(), E>,
) -> Result<Settings, SettingsUpdateError>
where
    SettingsUpdateError: From<E>,
{
    let mut settings = load(dir)?;
    change(&mut settings)?;
    store(dir, &settings).map_err(SettingsUpdateError::Write)?;
    Ok(settings)
}

/// Adds `raw` to the excluded paths in `<dir>/settings.json` and returns the
/// new settings. The entry is validated by [`Settings::add_excluded_path`];
/// unlike a protected path, it need not exist on disk.
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, the entry is
/// refused, or the write fails. The file is then left as it was.
pub fn add_excluded_path_in(dir: &Path, raw: &str) -> Result<Settings, SettingsUpdateError> {
    change_in(dir, |s| s.add_excluded_path(raw).map(drop))
}

/// Removes `raw` from the excluded paths in `<dir>/settings.json` and
/// returns the new settings.
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, the entry is not
/// listed, or the write fails. The file is then left as it was.
pub fn remove_excluded_path_in(dir: &Path, raw: &str) -> Result<Settings, SettingsUpdateError> {
    change_in(dir, |s| s.remove_excluded_path(raw))
}

/// Adds `raw` to the agent checkout roots in `<dir>/settings.json` and
/// returns the new settings. The entry is validated by
/// [`Settings::add_agent_checkout_root`].
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, the entry is
/// refused, or the write fails. The file is then left as it was.
pub fn add_agent_checkout_root_in(dir: &Path, raw: &str) -> Result<Settings, SettingsUpdateError> {
    change_in(dir, |s| s.add_agent_checkout_root(raw).map(drop))
}

/// Removes `raw` from the agent checkout roots in `<dir>/settings.json` and
/// returns the new settings.
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, the entry is not
/// listed, or the write fails. The file is then left as it was.
pub fn remove_agent_checkout_root_in(
    dir: &Path,
    raw: &str,
) -> Result<Settings, SettingsUpdateError> {
    change_in(dir, |s| s.remove_agent_checkout_root(raw))
}

/// Ignores the Volume `uuid` in `<dir>/settings.json` when `ignored`, or
/// stops ignoring it otherwise, and returns the new settings.
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, the id is empty,
/// or the write fails. The file is then left as it was.
pub fn set_volume_ignored_in(
    dir: &Path,
    uuid: &str,
    ignored: bool,
) -> Result<Settings, SettingsUpdateError> {
    change_in(dir, |s| s.set_volume_ignored(uuid, ignored))
}

/// Enables or disables the detector `id` in `<dir>/settings.json` and
/// returns the new settings. `id` must be one of [`detector_ids`].
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, the id is not a
/// detector, or the write fails. The file is then left as it was.
pub fn set_detector_enabled_in(
    dir: &Path,
    id: &str,
    enabled: bool,
) -> Result<Settings, SettingsUpdateError> {
    change_in(dir, |s| {
        s.set_detector_enabled(id, enabled, &detector_ids())
    })
}

/// Sets the days after which a regenerable Item counts as stale in
/// `<dir>/settings.json` and returns the new settings.
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, `days` is out of
/// range, or the write fails. The file is then left as it was.
pub fn set_stale_after_days_in(dir: &Path, days: u32) -> Result<Settings, SettingsUpdateError> {
    change_in(dir, |s| s.set_stale_after_days(days))
}

/// Sets the hours after which a cached Scan is shown as stale in
/// `<dir>/settings.json` and returns the new settings.
///
/// # Errors
///
/// [`SettingsUpdateError`] when the file cannot be loaded, `hours` is out of
/// range, or the write fails. The file is then left as it was.
pub fn set_scan_stale_after_hours_in(
    dir: &Path,
    hours: u32,
) -> Result<Settings, SettingsUpdateError> {
    change_in(dir, |s| s.set_scan_stale_after_hours(hours))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    /// A new, empty directory under the temp dir, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "leteo-settings-store-{}-{nanos}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join(FILE_NAME)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn protecting(paths: &[&str]) -> Settings {
        let mut settings = Settings::default();
        for path in paths {
            settings.add_protected_path(path).unwrap();
        }
        settings
    }

    #[test]
    fn store_writes_settings_json_and_leaves_no_temp_file() {
        let scratch = Scratch::new();
        let settings = protecting(&["/home/u/work"]);
        store(&scratch.0, &settings).unwrap();

        let parsed: Settings = serde_json::from_slice(&fs::read(scratch.file()).unwrap()).unwrap();
        assert_eq!(parsed, settings);
        assert_eq!(listing(&scratch.0), [FILE_NAME]);
    }

    #[test]
    fn store_twice_replaces_the_first_settings() {
        let scratch = Scratch::new();
        store(&scratch.0, &protecting(&["/a"])).unwrap();
        store(&scratch.0, &protecting(&["/b"])).unwrap();

        assert_eq!(load(&scratch.0).unwrap(), protecting(&["/b"]));
        assert_eq!(listing(&scratch.0), [FILE_NAME]);
    }

    #[test]
    fn a_failed_rename_keeps_the_old_target_and_removes_the_temp_file() {
        let scratch = Scratch::new();
        // A non-empty directory where the settings file goes: the temp file
        // is written and synced, then the rename over it fails.
        fs::create_dir_all(scratch.file()).unwrap();
        fs::write(scratch.file().join("kept"), b"earlier").unwrap();

        assert!(store(&scratch.0, &Settings::default()).is_err());

        assert_eq!(listing(&scratch.0), [FILE_NAME]);
        assert_eq!(listing(&scratch.file()), ["kept"]);
        assert_eq!(fs::read(scratch.file().join("kept")).unwrap(), b"earlier");
    }

    #[test]
    fn a_missing_file_loads_as_the_defaults() {
        let scratch = Scratch::new();
        assert_eq!(load(&scratch.0).unwrap(), Settings::default());
        assert!(listing(&scratch.0).is_empty());
    }

    #[test]
    fn a_missing_dir_loads_as_the_defaults() {
        let scratch = Scratch::new();
        assert_eq!(
            load(&scratch.0.join("absent")).unwrap(),
            Settings::default()
        );
    }

    #[test]
    fn a_corrupt_file_is_an_error_naming_it_and_is_left_unchanged() {
        let scratch = Scratch::new();
        let garbage = b"{\"protectedPaths\": [\"/home/u/work\"";
        fs::write(scratch.file(), garbage).unwrap();

        let err = load(&scratch.0).unwrap_err();
        assert!(matches!(err, SettingsStoreError::Parse { .. }), "{err:?}");
        assert!(err
            .to_string()
            .contains(&scratch.file().display().to_string()));
        assert_eq!(fs::read(scratch.file()).unwrap(), garbage);
        assert_eq!(listing(&scratch.0), [FILE_NAME]);
    }

    #[test]
    fn a_file_of_the_wrong_shape_is_an_error() {
        let scratch = Scratch::new();
        fs::write(scratch.file(), b"{\"protectedPaths\": 3}").unwrap();
        assert!(matches!(
            load(&scratch.0),
            Err(SettingsStoreError::Parse { .. })
        ));
    }

    #[test]
    fn an_unreadable_file_is_a_read_error_naming_it() {
        let scratch = Scratch::new();
        // A directory at the file's path cannot be read as a file.
        fs::create_dir_all(scratch.file()).unwrap();

        let err = load(&scratch.0).unwrap_err();
        assert!(matches!(err, SettingsStoreError::Read { .. }), "{err:?}");
        assert!(err
            .to_string()
            .contains(&scratch.file().display().to_string()));
    }

    #[test]
    fn a_partial_file_fills_the_rest_with_defaults() {
        let scratch = Scratch::new();
        fs::write(scratch.file(), b"{\"protectedPaths\":[\"/srv\"]}").unwrap();
        assert_eq!(load(&scratch.0).unwrap(), protecting(&["/srv"]));
    }

    #[test]
    fn load_store_load_round_trips_protected_paths() {
        let scratch = Scratch::new();
        let settings = protecting(&["/home/u/work", "/srv/data"]);
        store(&scratch.0, &settings).unwrap();

        let loaded = load(&scratch.0).unwrap();
        assert_eq!(loaded, settings);
        store(&scratch.0, &loaded).unwrap();
        assert_eq!(load(&scratch.0).unwrap(), settings);
    }

    #[test]
    fn store_writes_the_file_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;

        let scratch = Scratch::new();
        store(&scratch.0, &Settings::default()).unwrap();
        let mode = fs::metadata(scratch.file()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn store_creates_a_missing_dir_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;

        let scratch = Scratch::new();
        let dir = scratch.0.join("config");
        store(&dir, &Settings::default()).unwrap();
        let mode = fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        assert_eq!(listing(&dir), [FILE_NAME]);
    }

    #[test]
    fn store_fails_when_the_dir_cannot_be_created() {
        let scratch = Scratch::new();
        let dir = scratch.0.join("config");
        fs::write(&dir, b"not a directory").unwrap();

        assert!(store(&dir, &Settings::default()).is_err());
        assert_eq!(fs::read(&dir).unwrap(), b"not a directory");
    }

    #[test]
    fn exists_sees_files_and_dangling_symlinks_but_not_absent_paths() {
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new();
        fs::write(scratch.0.join("file"), b"").unwrap();
        symlink(scratch.0.join("gone"), scratch.0.join("dangling")).unwrap();

        assert!(exists(&scratch.0));
        assert!(exists(&scratch.0.join("file")));
        assert!(exists(&scratch.0.join("dangling")));
        assert!(!exists(&scratch.0.join("gone")));
    }

    #[test]
    fn adding_an_existing_path_persists_it() {
        let scratch = Scratch::new();
        let config = scratch.0.join("config");
        let target = scratch.0.join("work");
        fs::create_dir_all(&target).unwrap();
        let raw = format!("  {}/ ", target.display());

        let settings = add_protected_path_in(&config, &raw).unwrap();

        assert_eq!(settings.protected_paths, [target]);
        assert_eq!(load(&config).unwrap(), settings);
    }

    #[test]
    fn adding_a_missing_path_fails_and_leaves_the_file_unchanged() {
        let scratch = Scratch::new();
        let kept = scratch.0.join("kept");
        fs::create_dir_all(&kept).unwrap();
        store(&scratch.0, &protecting(&[kept.to_str().unwrap()])).unwrap();
        let before = fs::read(scratch.file()).unwrap();
        let gone = scratch.0.join("gone");

        let err = add_protected_path_in(&scratch.0, gone.to_str().unwrap()).unwrap_err();

        assert!(matches!(err, SettingsUpdateError::Missing(_)), "{err:?}");
        assert_eq!(
            err.to_string(),
            format!("{} does not exist", gone.display())
        );
        assert_eq!(fs::read(scratch.file()).unwrap(), before);
        assert_eq!(listing(&scratch.0), ["kept", FILE_NAME]);
    }

    #[test]
    fn adding_a_missing_path_creates_no_file() {
        let scratch = Scratch::new();
        let config = scratch.0.join("config");
        let gone = scratch.0.join("gone");

        assert!(add_protected_path_in(&config, gone.to_str().unwrap()).is_err());
        assert!(!exists(&config));
    }

    #[test]
    fn adding_a_refused_path_fails_with_the_core_reason() {
        let scratch = Scratch::new();
        let err = add_protected_path_in(&scratch.0, "relative/dir").unwrap_err();
        assert!(
            matches!(
                err,
                SettingsUpdateError::Invalid(ProtectedPathError::Relative)
            ),
            "{err:?}"
        );
        assert_eq!(err.to_string(), "type an absolute path");
        assert!(listing(&scratch.0).is_empty());
    }

    #[test]
    fn a_corrupt_file_fails_a_change_and_is_never_overwritten() {
        let scratch = Scratch::new();
        let garbage = b"{\"protectedPaths\": [\"/home/u/work\"";
        fs::write(scratch.file(), garbage).unwrap();

        let add = add_protected_path_in(&scratch.0, scratch.0.to_str().unwrap());
        assert!(matches!(add, Err(SettingsUpdateError::Load(_))), "{add:?}");
        let remove = remove_protected_path_in(&scratch.0, "/home/u/work");
        assert!(
            matches!(remove, Err(SettingsUpdateError::Load(_))),
            "{remove:?}"
        );
        let exclude = add_excluded_path_in(&scratch.0, "/srv/media");
        assert!(
            matches!(exclude, Err(SettingsUpdateError::Load(_))),
            "{exclude:?}"
        );

        assert_eq!(fs::read(scratch.file()).unwrap(), garbage);
        assert_eq!(listing(&scratch.0), [FILE_NAME]);
    }

    #[test]
    fn removing_a_listed_path_persists_it_even_when_it_is_gone_from_disk() {
        let scratch = Scratch::new();
        store(&scratch.0, &protecting(&["/nowhere/a", "/nowhere/b"])).unwrap();

        let settings = remove_protected_path_in(&scratch.0, "/nowhere/a/").unwrap();

        assert_eq!(settings, protecting(&["/nowhere/b"]));
        assert_eq!(load(&scratch.0).unwrap(), settings);
    }

    #[test]
    fn removing_an_unlisted_path_fails_and_leaves_the_file_unchanged() {
        let scratch = Scratch::new();
        store(&scratch.0, &protecting(&["/nowhere/a"])).unwrap();
        let before = fs::read(scratch.file()).unwrap();

        let err = remove_protected_path_in(&scratch.0, "/nowhere/b").unwrap_err();

        assert_eq!(err.to_string(), "/nowhere/b is not a protected path");
        assert_eq!(fs::read(scratch.file()).unwrap(), before);
    }

    #[test]
    fn a_poisoned_lock_is_recovered_and_a_change_still_succeeds() {
        let scratch = Scratch::new();
        let lock = SettingsLock::default();
        let held = lock.clone();
        let panicked = std::thread::spawn(move || {
            let _guard = held.hold();
            panic!("a change failed while holding the lock");
        })
        .join();
        assert!(panicked.is_err());
        assert!(lock.0.is_poisoned());

        let _held = lock.hold();
        let settings = add_protected_path_in(&scratch.0, scratch.0.to_str().unwrap()).unwrap();

        assert_eq!(settings.protected_paths, std::slice::from_ref(&scratch.0));
        assert_eq!(load(&scratch.0).unwrap(), settings);
    }

    /// Writes `protectedPaths` as given, bypassing [`store`], as a hand edit
    /// would.
    fn hand_edit(scratch: &Scratch, paths: &[&str]) -> Vec<u8> {
        let bytes = serde_json::to_vec(&serde_json::json!({ "protectedPaths": paths })).unwrap();
        fs::write(scratch.file(), &bytes).unwrap();
        bytes
    }

    #[test]
    fn a_relative_entry_fails_the_load_naming_it_and_is_left_unchanged() {
        let scratch = Scratch::new();
        let before = hand_edit(&scratch, &["work"]);

        let err = load(&scratch.0).unwrap_err();

        assert!(
            matches!(
                &err,
                SettingsStoreError::Invalid {
                    source: InvalidEntry::Protected(ProtectedPathError::StoredRelative(entry)),
                    ..
                } if entry == Path::new("work")
            ),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!(
                "settings {} are not valid: protected path work is not absolute",
                scratch.file().display()
            )
        );
        assert_eq!(fs::read(scratch.file()).unwrap(), before);
        assert_eq!(listing(&scratch.0), [FILE_NAME]);
    }

    #[test]
    fn a_parent_dir_entry_fails_the_load_naming_it_and_is_left_unchanged() {
        let scratch = Scratch::new();
        let before = hand_edit(&scratch, &["/srv", "/home/u/../u/work"]);

        let err = load(&scratch.0).unwrap_err();

        assert!(
            matches!(
                &err,
                SettingsStoreError::Invalid {
                    source: InvalidEntry::Protected(ProtectedPathError::StoredParentDir(entry)),
                    ..
                } if entry == Path::new("/home/u/../u/work")
            ),
            "{err:?}"
        );
        assert!(
            err.to_string()
                .ends_with("protected path /home/u/../u/work contains .."),
            "{err}"
        );
        assert_eq!(fs::read(scratch.file()).unwrap(), before);
    }

    #[test]
    fn an_invalid_entry_fails_a_change_and_is_never_overwritten() {
        let scratch = Scratch::new();
        let before = hand_edit(&scratch, &["work"]);

        let add = add_protected_path_in(&scratch.0, scratch.0.to_str().unwrap());
        assert!(matches!(add, Err(SettingsUpdateError::Load(_))), "{add:?}");
        let remove = remove_protected_path_in(&scratch.0, "work");
        assert!(
            matches!(remove, Err(SettingsUpdateError::Load(_))),
            "{remove:?}"
        );

        assert_eq!(fs::read(scratch.file()).unwrap(), before);
        assert_eq!(listing(&scratch.0), [FILE_NAME]);
    }

    #[test]
    fn hand_edited_spellings_of_one_entry_load_as_one_normalised_entry() {
        let scratch = Scratch::new();
        let before = hand_edit(&scratch, &["/home/u/work/", "/home/u//work"]);

        let loaded = load(&scratch.0).unwrap();

        assert_eq!(loaded.protected_paths, [PathBuf::from("/home/u/work")]);
        assert_eq!(fs::read(scratch.file()).unwrap(), before);
    }

    #[test]
    fn every_field_round_trips_through_store_and_load() {
        let scratch = Scratch::new();
        let settings = Settings {
            stale_after_days: 30,
            agent_checkout_roots: vec!["~/agents/*".to_string(), "/srv/worktrees".to_string()],
            scan_stale_after_hours: 6,
            protected_paths: vec![PathBuf::from("/home/u/work")],
            excluded_paths: vec![PathBuf::from("/srv/media"), PathBuf::from("/home/u/vm")],
            ignored_volumes: vec!["0a1b-2c3d".to_string()],
            disabled_detectors: vec!["docker".to_string(), "cache-remainder".to_string()],
        };
        let defaults = Settings::default();
        assert_ne!(settings.stale_after_days, defaults.stale_after_days);
        assert_ne!(settings.agent_checkout_roots, defaults.agent_checkout_roots);
        assert_ne!(
            settings.scan_stale_after_hours,
            defaults.scan_stale_after_hours
        );
        assert_ne!(settings.protected_paths, defaults.protected_paths);
        assert_ne!(settings.excluded_paths, defaults.excluded_paths);
        assert_ne!(settings.ignored_volumes, defaults.ignored_volumes);
        assert_ne!(settings.disabled_detectors, defaults.disabled_detectors);

        store(&scratch.0, &settings).unwrap();

        assert_eq!(load(&scratch.0).unwrap(), settings);
    }

    #[test]
    fn every_new_helper_persists_its_change_and_keeps_the_protected_paths() {
        let scratch = Scratch::new();
        let protected = protecting(&["/home/u/work"]);
        store(&scratch.0, &protected).unwrap();
        let dir = scratch.0.as_path();

        let mut expected = protected.clone();
        let mut check = |settings: Settings, change: &dyn Fn(&mut Settings)| {
            change(&mut expected);
            assert_eq!(settings, expected);
            let loaded = load(dir).unwrap();
            assert_eq!(loaded, expected);
            assert_eq!(loaded.protected_paths, protected.protected_paths);
        };

        // Excluding a path that does not exist is allowed.
        check(
            add_excluded_path_in(dir, " /nowhere/media/ ").unwrap(),
            &|s| {
                s.excluded_paths.push(PathBuf::from("/nowhere/media"));
            },
        );
        check(
            remove_excluded_path_in(dir, "/nowhere/media").unwrap(),
            &|s| {
                s.excluded_paths.clear();
            },
        );
        check(
            add_agent_checkout_root_in(dir, "~/agents/*").unwrap(),
            &|s| {
                s.agent_checkout_roots.push("~/agents/*".to_string());
            },
        );
        check(
            remove_agent_checkout_root_in(dir, "~/agents/*").unwrap(),
            &|s| {
                s.agent_checkout_roots.pop();
            },
        );
        check(
            set_volume_ignored_in(dir, "0a1b-2c3d", true).unwrap(),
            &|s| {
                s.ignored_volumes.push("0a1b-2c3d".to_string());
            },
        );
        check(
            set_volume_ignored_in(dir, "0a1b-2c3d", false).unwrap(),
            &|s| {
                s.ignored_volumes.clear();
            },
        );
        check(
            set_detector_enabled_in(dir, "docker", false).unwrap(),
            &|s| {
                s.disabled_detectors.push("docker".to_string());
            },
        );
        check(
            set_detector_enabled_in(dir, "docker", true).unwrap(),
            &|s| {
                s.disabled_detectors.clear();
            },
        );
        check(set_stale_after_days_in(dir, 30).unwrap(), &|s| {
            s.stale_after_days = 30;
        });
        check(set_scan_stale_after_hours_in(dir, 6).unwrap(), &|s| {
            s.scan_stale_after_hours = 6;
        });
    }

    #[test]
    fn refused_changes_fail_with_the_core_reason_and_leave_the_file_unchanged() {
        let scratch = Scratch::new();
        store(&scratch.0, &protecting(&["/home/u/work"])).unwrap();
        let before = fs::read(scratch.file()).unwrap();
        let dir = scratch.0.as_path();

        let refusals = [
            add_excluded_path_in(dir, "/").unwrap_err(),
            remove_excluded_path_in(dir, "/srv").unwrap_err(),
            add_agent_checkout_root_in(dir, "agents").unwrap_err(),
            remove_agent_checkout_root_in(dir, "~/agents").unwrap_err(),
            set_volume_ignored_in(dir, " ", true).unwrap_err(),
            set_detector_enabled_in(dir, "no-such-detector", false).unwrap_err(),
            set_stale_after_days_in(dir, 0).unwrap_err(),
            set_scan_stale_after_hours_in(dir, 8761).unwrap_err(),
        ];
        let messages: Vec<String> = refusals.iter().map(ToString::to_string).collect();

        assert!(matches!(
            refusals,
            [
                SettingsUpdateError::Excluded(ExcludedPathError::Root),
                SettingsUpdateError::Excluded(ExcludedPathError::NotListed(_)),
                SettingsUpdateError::AgentRoot(AgentRootError::Unrooted),
                SettingsUpdateError::AgentRoot(AgentRootError::NotListed(_)),
                SettingsUpdateError::Volume(VolumeIdError::Empty),
                SettingsUpdateError::Detector(DetectorIdError::Unknown(_)),
                SettingsUpdateError::Threshold(ThresholdError::StaleAfterDays),
                SettingsUpdateError::Threshold(ThresholdError::ScanStaleAfterHours),
            ]
        ));
        assert_eq!(
            messages,
            [
                "excluding / would skip the whole Volume",
                "/srv is not an excluded path",
                "type a path starting with / or ~/",
                "~/agents is not listed",
                "a Volume needs a UUID",
                "no-such-detector is not a detector",
                "type a number of days from 1 to 3650",
                "type a number of hours from 1 to 8760",
            ]
        );
        assert_eq!(fs::read(scratch.file()).unwrap(), before);
        assert_eq!(listing(&scratch.0), [FILE_NAME]);
    }

    #[test]
    fn a_relative_excluded_entry_fails_the_load_naming_it_and_is_left_unchanged() {
        let scratch = Scratch::new();
        let before =
            serde_json::to_vec(&serde_json::json!({ "excludedPaths": ["/srv", "media"] })).unwrap();
        fs::write(scratch.file(), &before).unwrap();

        let err = load(&scratch.0).unwrap_err();

        assert!(
            matches!(
                &err,
                SettingsStoreError::Invalid {
                    source: InvalidEntry::Excluded(ExcludedPathError::StoredRelative(entry)),
                    ..
                } if entry == Path::new("media")
            ),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!(
                "settings {} are not valid: excluded path media is not absolute",
                scratch.file().display()
            )
        );
        let exclude = add_excluded_path_in(&scratch.0, "/home/u/vm");
        assert!(
            matches!(exclude, Err(SettingsUpdateError::Load(_))),
            "{exclude:?}"
        );
        assert_eq!(fs::read(scratch.file()).unwrap(), before);
        assert_eq!(listing(&scratch.0), [FILE_NAME]);
    }

    #[test]
    fn a_root_excluded_entry_fails_the_load_naming_it_and_is_left_unchanged() {
        let scratch = Scratch::new();
        let before =
            serde_json::to_vec(&serde_json::json!({ "excludedPaths": ["/srv", "/"] })).unwrap();
        fs::write(scratch.file(), &before).unwrap();

        let err = load(&scratch.0).unwrap_err();

        assert!(
            matches!(
                &err,
                SettingsStoreError::Invalid {
                    source: InvalidEntry::Excluded(ExcludedPathError::StoredRoot(entry)),
                    ..
                } if entry == Path::new("/")
            ),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!(
                "settings {} are not valid: excluded path / would skip the whole Volume",
                scratch.file().display()
            )
        );
        let exclude = add_excluded_path_in(&scratch.0, "/home/u/vm");
        assert!(
            matches!(exclude, Err(SettingsUpdateError::Load(_))),
            "{exclude:?}"
        );
        assert_eq!(fs::read(scratch.file()).unwrap(), before);
        assert_eq!(listing(&scratch.0), [FILE_NAME]);
    }
}
