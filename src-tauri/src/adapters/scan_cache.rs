//! Keeps the last completed Scan of each Volume on disk, so the app opens on
//! it instead of an empty Overview.
//!
//! One file per Volume, `<dir>/scans/<uuid>.json`, holding a versioned
//! envelope around the serialised [`ScanReport`]. The report is read back as
//! JSON and passed to the webview as stored: core's Scan types serialise only.
//!
//! A write replaces the file through [`atomic_file::replace`], so a crash
//! leaves either the old Scan or the new one, and a path already at the temp
//! name — a symlink included — is never followed. A
//! file that cannot be read back — missing, truncated, another version,
//! another Volume — is no cache, never an error.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use leteo_core::domain::{ScanOutcome, ScanReport, SCAN_CACHE_SCHEMA_VERSION};
use serde_json::Value;

use super::atomic_file;

/// The directory under the cache dir that holds one file per Volume.
const SCANS_DIR: &str = "scans";

/// The longest Volume id that names a cache file.
const MAX_ID_LEN: usize = 64;

/// A cached Scan as the webview receives it, once turned into JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedScan {
    /// The cached report, passed through as stored.
    pub report: Value,
    /// Seconds after `report.scannedAt` at which the Overview shows it as
    /// stale.
    pub stale_after_secs: u64,
    /// Days unused after which a regenerable Item is pre-selected (a Your
    /// call Item never is), from the current settings, so the webview can
    /// recompute the cached pre-selection.
    pub stale_after_days: u32,
}

impl From<CachedScan> for Value {
    /// `{ "report": …, "staleAfterSecs": …, "staleAfterDays": … }`, camelCase
    /// like every IPC type.
    fn from(cached: CachedScan) -> Self {
        let mut json = serde_json::Map::new();
        json.insert("report".into(), cached.report);
        json.insert("staleAfterSecs".into(), cached.stale_after_secs.into());
        json.insert("staleAfterDays".into(), cached.stale_after_days.into());
        Value::Object(json)
    }
}

/// Where the cache file of Volume `uuid` lives under `dir`.
///
/// `None` unless `uuid` is 1 to 64 ASCII hex digits and dashes, so an id can
/// never name a path outside `scans/`.
pub fn cache_path(dir: &Path, uuid: &str) -> Option<PathBuf> {
    let valid = (1..=MAX_ID_LEN).contains(&uuid.len())
        && uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    valid.then(|| dir.join(SCANS_DIR).join(format!("{uuid}.json")))
}

/// Writes a completed Scan's report as the cache of its Volume, replacing the
/// file atomically. A cancelled Scan writes nothing.
///
/// # Errors
///
/// `InvalidInput` when the Volume's id cannot name a cache file; otherwise
/// any error creating `scans/`, writing or syncing the temp file, or renaming
/// it. The temp file is removed after a failure.
pub fn store(dir: &Path, outcome: &ScanOutcome) -> io::Result<()> {
    let ScanOutcome::Completed { report } = outcome else {
        return Ok(());
    };
    let uuid = report.volume.uuid.as_str();
    let path = cache_path(dir, uuid).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the Volume id cannot name a scan cache file",
        )
    })?;
    let scans = dir.join(SCANS_DIR);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&scans)?;
    atomic_file::replace(&path, |out| write_envelope(out, uuid, report))
}

/// Writes `{"schemaVersion":…,"volumeId":…,"report":…}`, streaming the report
/// rather than building it as a [`Value`] first.
fn write_envelope(out: &mut impl Write, uuid: &str, report: &ScanReport) -> io::Result<()> {
    write!(
        out,
        "{{\"schemaVersion\":{SCAN_CACHE_SCHEMA_VERSION},\"volumeId\":"
    )?;
    serde_json::to_writer(&mut *out, uuid)?;
    out.write_all(b",\"report\":")?;
    serde_json::to_writer(&mut *out, report)?;
    out.write_all(b"}")
}

/// Reads the cached Scan of Volume `uuid`, or `None` when there is no usable
/// one. `stale_after_secs` and `stale_after_days` come from the current
/// settings and are returned beside the report as given.
///
/// Every reason other than a missing file is logged as one line naming the
/// reason and the cache file, never its content.
pub fn load(
    dir: &Path,
    uuid: &str,
    stale_after_secs: u64,
    stale_after_days: u32,
) -> Option<CachedScan> {
    let Some(path) = cache_path(dir, uuid) else {
        eprintln!("[leteo] scan cache ignored: the Volume id cannot name a cache file");
        return None;
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            eprintln!("[leteo] scan cache {} ignored: {e}", path.display());
            return None;
        }
    };
    match report_of(&bytes, uuid) {
        Ok(report) => Some(CachedScan {
            report,
            stale_after_secs,
            stale_after_days,
        }),
        Err(reason) => {
            eprintln!("[leteo] scan cache {} ignored: {reason}", path.display());
            None
        }
    }
}

/// The report inside a cache file's bytes, or why there is none to use.
fn report_of(bytes: &[u8], uuid: &str) -> Result<Value, String> {
    let json: Value = serde_json::from_slice(bytes).map_err(|e| format!("not valid JSON ({e})"))?;
    let Value::Object(mut envelope) = json else {
        return Err("not a JSON object".into());
    };
    let version = envelope.get("schemaVersion").and_then(Value::as_u64);
    if version != Some(u64::from(SCAN_CACHE_SCHEMA_VERSION)) {
        return Err(format!(
            "schema version {version:?}, expected {SCAN_CACHE_SCHEMA_VERSION}"
        ));
    }
    if envelope.get("volumeId").and_then(Value::as_str) != Some(uuid) {
        return Err("written for another Volume".into());
    }
    envelope
        .remove("report")
        .filter(Value::is_object)
        .ok_or_else(|| "no report".into())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use leteo_core::domain::{
        Category, CategoryResult, CleanMethod, DeniedPath, DeniedReason, Item, PinIndex, Safety,
        ScanItem, Staleness, Volume, VolumeMount,
    };
    use serde_json::json;

    use super::*;

    const UUID: &str = "8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a";
    const BAD_IDS: [&str; 3] = ["", "../../x", "a/b"];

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
                "leteo-scan-cache-{}-{nanos}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn scans(&self) -> PathBuf {
            self.0.join(SCANS_DIR)
        }

        fn file(&self) -> PathBuf {
            self.scans().join(format!("{UUID}.json"))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn report(uuid: &str, scanned_at: i64) -> ScanReport {
        ScanReport {
            volume: Volume {
                uuid: uuid.into(),
                fs_type: "btrfs".into(),
                encrypted: false,
                size_bytes: 10,
                used_bytes: 5,
                avail_bytes: 5,
                mounts: vec![VolumeMount {
                    target: "/".into(),
                    fsroot: "/@".into(),
                    subvolume: Some("/@".into()),
                    options: vec!["rw".into()],
                }],
                contains_home: true,
            },
            categories: Vec::new(),
            denied: Vec::new(),
            unclaimed_bytes: 3,
            duration_ms: 42,
            scanned_at,
            snapper_configured: false,
            pins: PinIndex::default(),
        }
    }

    fn completed(report: ScanReport) -> ScanOutcome {
        ScanOutcome::Completed {
            report: Box::new(report),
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

    fn read_json(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    /// Writes `envelope` as the cache file of [`UUID`].
    fn seed(scratch: &Scratch, envelope: &Value) {
        fs::create_dir_all(scratch.scans()).unwrap();
        fs::write(scratch.file(), serde_json::to_vec(envelope).unwrap()).unwrap();
    }

    fn envelope(schema_version: u32, volume_id: &str) -> Value {
        json!({
            "schemaVersion": schema_version,
            "volumeId": volume_id,
            "report": serde_json::to_value(report(volume_id, 1)).unwrap(),
        })
    }

    #[test]
    fn cache_path_accepts_hex_and_dash_ids() {
        let dir = Path::new("/cache");
        assert_eq!(
            cache_path(dir, UUID),
            Some(PathBuf::from(format!("/cache/scans/{UUID}.json")))
        );
        assert_eq!(
            cache_path(dir, "1A2B-3C4D"),
            Some(PathBuf::from("/cache/scans/1A2B-3C4D.json"))
        );
        assert!(cache_path(dir, &"a".repeat(64)).is_some());
    }

    #[test]
    fn cache_path_rejects_ids_that_are_not_a_file_name() {
        let dir = Path::new("/cache");
        for id in BAD_IDS {
            assert_eq!(cache_path(dir, id), None, "{id:?}");
        }
        assert_eq!(cache_path(dir, &"x".repeat(65)), None);
        assert_eq!(cache_path(dir, &"a".repeat(65)), None);
    }

    #[test]
    fn store_writes_the_envelope_and_leaves_no_temp_file() {
        let scratch = Scratch::new();
        store(&scratch.0, &completed(report(UUID, 7))).unwrap();

        let json = read_json(&scratch.file());
        assert_eq!(json["schemaVersion"], SCAN_CACHE_SCHEMA_VERSION);
        assert_eq!(json["volumeId"], UUID);
        assert_eq!(json["report"]["scannedAt"], 7);
        assert_eq!(listing(&scratch.scans()), [format!("{UUID}.json")]);
    }

    #[test]
    fn store_twice_replaces_the_first_report() {
        let scratch = Scratch::new();
        store(&scratch.0, &completed(report(UUID, 1))).unwrap();
        store(&scratch.0, &completed(report(UUID, 2))).unwrap();

        assert_eq!(read_json(&scratch.file())["report"]["scannedAt"], 2);
        assert_eq!(listing(&scratch.scans()), [format!("{UUID}.json")]);
    }

    #[test]
    fn a_stored_scan_loads_back_with_the_same_report() {
        let scratch = Scratch::new();
        let report = report(UUID, 1_800_000_000);
        store(&scratch.0, &completed(report.clone())).unwrap();

        let cached = load(&scratch.0, UUID, 86_400, 14).unwrap();
        assert_eq!(cached.report, serde_json::to_value(&report).unwrap());
        assert_eq!(cached.stale_after_secs, 86_400);
        assert_eq!(cached.stale_after_days, 14);
    }

    #[test]
    fn a_cancelled_scan_leaves_the_cache_untouched() {
        let scratch = Scratch::new();
        fs::create_dir_all(scratch.scans()).unwrap();
        fs::write(scratch.file(), b"earlier scan").unwrap();
        let before = listing(&scratch.scans());

        store(&scratch.0, &ScanOutcome::Cancelled).unwrap();

        assert_eq!(fs::read(scratch.file()).unwrap(), b"earlier scan");
        assert_eq!(listing(&scratch.scans()), before);
    }

    #[test]
    fn a_cancelled_scan_creates_no_directory() {
        let scratch = Scratch::new();
        store(&scratch.0, &ScanOutcome::Cancelled).unwrap();
        assert!(listing(&scratch.0).is_empty());
    }

    #[test]
    fn store_fails_when_scans_cannot_be_created() {
        let scratch = Scratch::new();
        fs::write(scratch.scans(), b"not a directory").unwrap();

        assert!(store(&scratch.0, &completed(report(UUID, 1))).is_err());
        assert_eq!(listing(&scratch.0), [SCANS_DIR]);
        assert_eq!(fs::read(scratch.scans()).unwrap(), b"not a directory");
    }

    #[test]
    fn a_failed_rename_keeps_the_old_target_and_removes_the_temp_file() {
        let scratch = Scratch::new();
        // A non-empty directory where the cache file goes: the temp file is
        // written and synced, then the rename over it fails.
        fs::create_dir_all(scratch.file()).unwrap();
        fs::write(scratch.file().join("kept"), b"earlier").unwrap();

        assert!(store(&scratch.0, &completed(report(UUID, 1))).is_err());

        assert_eq!(listing(&scratch.scans()), [format!("{UUID}.json")]);
        assert_eq!(listing(&scratch.file()), ["kept"]);
        assert_eq!(fs::read(scratch.file().join("kept")).unwrap(), b"earlier");
    }

    #[test]
    fn store_writes_the_cache_file_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;

        let scratch = Scratch::new();
        store(&scratch.0, &completed(report(UUID, 1))).unwrap();
        let mode = fs::metadata(scratch.file()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn store_refuses_a_volume_id_that_is_not_a_file_name() {
        let scratch = Scratch::new();
        let err = store(&scratch.0, &completed(report("../../x", 1))).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(listing(&scratch.0).is_empty());
    }

    #[test]
    fn store_creates_scans_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;

        let scratch = Scratch::new();
        store(&scratch.0, &completed(report(UUID, 1))).unwrap();
        let mode = fs::metadata(scratch.scans()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn a_cached_scan_becomes_camel_case_json() {
        let cached = CachedScan {
            report: json!({ "scannedAt": 1 }),
            stale_after_secs: 86_400,
            stale_after_days: 14,
        };
        assert_eq!(
            Value::from(cached),
            json!({
                "report": { "scannedAt": 1 },
                "staleAfterSecs": 86_400,
                "staleAfterDays": 14,
            })
        );
    }

    #[test]
    fn a_loaded_scan_carries_the_given_stale_after_days_into_its_json() {
        let scratch = Scratch::new();
        store(&scratch.0, &completed(report(UUID, 1))).unwrap();

        let json = Value::from(load(&scratch.0, UUID, 86_400, 30).unwrap());
        assert_eq!(json["staleAfterDays"], 30);
        assert_eq!(json["staleAfterSecs"], 86_400);
    }

    #[test]
    fn a_missing_file_is_no_cache() {
        let scratch = Scratch::new();
        assert!(load(&scratch.0, UUID, 1, 14).is_none());
    }

    #[test]
    fn a_file_of_another_schema_version_is_no_cache() {
        for version in [SCAN_CACHE_SCHEMA_VERSION + 1, 0] {
            let scratch = Scratch::new();
            seed(&scratch, &envelope(version, UUID));
            assert!(load(&scratch.0, UUID, 1, 14).is_none(), "{version}");
        }
    }

    #[test]
    fn the_seeded_envelope_loads_when_nothing_is_wrong_with_it() {
        let scratch = Scratch::new();
        seed(&scratch, &envelope(SCAN_CACHE_SCHEMA_VERSION, UUID));
        assert!(load(&scratch.0, UUID, 1, 14).is_some());
    }

    #[test]
    fn a_truncated_file_is_no_cache() {
        let scratch = Scratch::new();
        store(&scratch.0, &completed(report(UUID, 1))).unwrap();
        let bytes = fs::read(scratch.file()).unwrap();
        fs::write(scratch.file(), &bytes[..bytes.len() / 2]).unwrap();

        assert!(load(&scratch.0, UUID, 1, 14).is_none());
    }

    #[test]
    fn a_file_that_is_not_an_envelope_is_no_cache() {
        let scratch = Scratch::new();
        seed(&scratch, &json!([]));
        assert!(load(&scratch.0, UUID, 1, 14).is_none());

        seed(
            &scratch,
            &json!({ "schemaVersion": SCAN_CACHE_SCHEMA_VERSION, "volumeId": UUID }),
        );
        assert!(load(&scratch.0, UUID, 1, 14).is_none());

        seed(
            &scratch,
            &json!({ "schemaVersion": SCAN_CACHE_SCHEMA_VERSION, "volumeId": UUID, "report": null }),
        );
        assert!(load(&scratch.0, UUID, 1, 14).is_none());
    }

    #[test]
    fn a_file_of_another_volume_is_no_cache() {
        let scratch = Scratch::new();
        seed(&scratch, &envelope(SCAN_CACHE_SCHEMA_VERSION, "1A2B-3C4D"));
        assert!(load(&scratch.0, UUID, 1, 14).is_none());
    }

    #[test]
    fn an_id_that_is_not_a_file_name_is_no_cache() {
        let scratch = Scratch::new();
        // A readable envelope one level above `scans/`, where `../x` would
        // point if the id were joined unchecked.
        fs::write(
            scratch.0.join("x.json"),
            serde_json::to_vec(&envelope(SCAN_CACHE_SCHEMA_VERSION, "../x")).unwrap(),
        )
        .unwrap();

        for id in BAD_IDS.into_iter().chain(["../x"]) {
            assert!(load(&scratch.0, id, 1, 14).is_none(), "{id:?}");
        }
        assert!(load(&scratch.0, &"x".repeat(65), 1, 14).is_none());
    }

    /// A report with one Category holding one Item, and one denied path, so
    /// every struct the webview reads back appears in its JSON.
    fn populated_report() -> ScanReport {
        let path = PathBuf::from("/home/u/p/target");
        let item = Item {
            path: path.clone(),
            category: Category::BuildArtifacts,
            safety: Safety::Regenerates,
            clean: CleanMethod::RemoveTree { path },
            size_bytes: 2048,
            staleness: Staleness::Unknown,
            orphaned: false,
            project: None,
            detector: "cargo-target",
            label: "Cargo target",
            recurrence_tip: None,
            note: None,
            owner: None,
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
            agent_worktree: None,
        };
        let command = item.clean.display();
        let mut report = report(UUID, 1);
        report.categories = vec![CategoryResult {
            id: "cargo-target",
            category: Category::BuildArtifacts,
            label: "Cargo target",
            items: vec![ScanItem {
                item,
                preselected: true,
                protected: false,
                size_complete: true,
                read_only_dirs: false,
                command,
            }],
            readings: Vec::new(),
            total_bytes: 2048,
            error: None,
            denied: None,
        }];
        report.denied = vec![DeniedPath {
            path: "/root".into(),
            reason: DeniedReason::PermissionDenied,
            uid: Some(0),
            mode: Some(0o700),
        }];
        report
    }

    /// The sorted keys of the JSON object `value`.
    fn keys(value: &Value) -> Vec<&str> {
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn cached_report_shape_is_pinned_to_the_schema_version() {
        let json = serde_json::to_value(populated_report()).unwrap();
        let category = &json["categories"][0];
        let item = &category["items"][0];

        // These are the keys a cache file of SCAN_CACHE_SCHEMA_VERSION holds.
        // If a list below changes, the cache shape changed: bump
        // SCAN_CACHE_SCHEMA_VERSION, update the version asserted here, and
        // update the TS `isCachedScan` guard in src/lib/scan.ts to match.
        // Otherwise an old cache file is shown as if it had the new shape.
        assert_eq!(SCAN_CACHE_SCHEMA_VERSION, 4);
        assert_eq!(
            keys(&json),
            [
                "categories",
                "denied",
                "durationMs",
                "pins",
                "scannedAt",
                "snapperConfigured",
                "unclaimedBytes",
                "volume",
            ]
        );
        assert_eq!(
            keys(&json["volume"]),
            [
                "availBytes",
                "containsHome",
                "encrypted",
                "fsType",
                "mounts",
                "sizeBytes",
                "usedBytes",
                "uuid",
            ]
        );
        assert_eq!(
            keys(category),
            [
                "category",
                "denied",
                "error",
                "id",
                "items",
                "label",
                "readings",
                "totalBytes",
            ]
        );
        assert_eq!(
            keys(item),
            [
                // Null but for an agent worktree; an older file lacking the
                // key is still this shape.
                "agentWorktree",
                "category",
                "clean",
                "command",
                "detector",
                // Always null here: no engine feeds the Steam games pass yet
                // (D272), and an older file lacking the key is still this
                // shape.
                "game",
                "label",
                "note",
                "orphaned",
                "owner",
                "path",
                "preselected",
                "project",
                "protected",
                // False in a file an older build wrote without it, which is
                // still this shape.
                "readOnlyDirs",
                "recurrenceTip",
                "safety",
                "sizeBytes",
                "sizeComplete",
                // Always null here: snapshot Items are never cached, and an
                // older file lacking the key is still this shape.
                "snapshot",
                "staleness",
                "toolchain",
                "unavailable",
            ]
        );
        assert_eq!(keys(&item["clean"]), ["kind", "path"]);
        assert_eq!(keys(&json["denied"][0]), ["mode", "path", "reason", "uid"]);
    }
}
