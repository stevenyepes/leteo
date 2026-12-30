//! What a Scan reports: its outcome, the Items it found per Category, the
//! paths it could not read, and its live progress.
//!
//! These types serialise only: [`Item`] and [`Volume`] hold `&'static str`.

use super::{Category, Item, PinIndex, Volume};

/// The version of the on-disk scan cache: the serialised [`ScanReport`] and
/// the envelope that wraps it. Bump it whenever the serialised shape of either
/// changes. A cache file with any other version is discarded, never migrated.
pub const SCAN_CACHE_SCHEMA_VERSION: u32 = 4;

/// How a Scan of one Volume ended.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "outcome",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ScanOutcome {
    /// The walk finished; here is what it found.
    Completed {
        /// The full report, boxed so the enum stays small beside `Cancelled`.
        report: Box<ScanReport>,
    },
    /// The user stopped the Scan; nothing is reported.
    Cancelled,
}

/// How a rescan of one Category ended.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "outcome",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum RescanOutcome {
    /// The rescan finished; here is the Category's fresh result.
    Completed {
        /// The Category's result, replacing the earlier one.
        category: CategoryResult,
    },
    /// The user stopped the rescan; the earlier result stands.
    Cancelled,
}

/// What a completed Scan of one Volume found.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    /// The Volume that was scanned.
    pub volume: Volume,
    /// One result per detector, in registry order, then `cache-remainder`
    /// last.
    pub categories: Vec<CategoryResult>,
    /// The paths the walk could not read, sorted by path.
    pub denied: Vec<DeniedPath>,
    /// Used space no Item or reading accounts for, saturating at zero.
    pub unclaimed_bytes: u64,
    /// How long the Scan took, in milliseconds.
    pub duration_ms: u64,
    /// When the Scan started, in Unix seconds: the `now` the Scan was given,
    /// taken before the walk.
    pub scanned_at: i64,
    /// Whether snapper has at least one config on this machine. Core always
    /// sets `false`; the app's snapper adapter fills it in after the walk.
    pub snapper_configured: bool,
    /// The pin index of this Scan's walk; covers only the scanned Volume; a
    /// rescan leaves it as the Scan built it.
    pub pins: PinIndex,
}

/// What one detector found in a Scan.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryResult {
    /// The detector's id, or `cache-remainder`.
    pub id: &'static str,
    /// The rail screen its Items are listed under.
    pub category: Category,
    /// The detector's label: the finer kind within the Category.
    pub label: &'static str,
    /// Its Items, largest first, then by path.
    pub items: Vec<ScanItem>,
    /// What its probe measured; empty for detectors that are not probes.
    pub readings: Vec<ProbeReading>,
    /// The sum of its Items and readings, saturating.
    pub total_bytes: u64,
    /// Why its probe failed, if it did.
    pub error: Option<String>,
    /// Why its probe could not look, when the reason is one the user can act
    /// on, such as a root-only socket. Not an error: the Scan and the Category
    /// still complete.
    pub denied: Option<DeniedReason>,
}

/// One Item as a Scan lists it. Its fields serialise flat, beside the Item's
/// own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanItem {
    /// The Item found.
    #[serde(flatten)]
    pub item: Item,
    /// Whether it starts selected; only Items that regenerate ever are.
    pub preselected: bool,
    /// Whether it is, is under, or holds one of `Settings::protected_paths`
    /// at Scan time. A protected Item is never preselected.
    pub protected: bool,
    /// False when something inside it could not be read, so its size is a
    /// lower bound.
    pub size_complete: bool,
    /// True when the Scan found, at or inside a path it removes, a non-empty
    /// folder whose owner-write bit is off, and its clean method does not
    /// make such folders writable first: `rm -rf` cannot unlink what that
    /// folder holds, so removing the Item may fail partway. A warning only:
    /// it never changes the clean method or pre-selection. Absent from a Scan
    /// cached by an older build, which reads as false.
    pub read_only_dirs: bool,
    /// `item.clean.display()`: the exact shell-quoted line that removes it.
    pub command: String,
}

/// A path the walk could not read.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeniedPath {
    /// The path, decoded lossily.
    pub path: String,
    /// Why it could not be read.
    pub reason: DeniedReason,
    /// Its owner's uid, when known.
    pub uid: Option<u32>,
    /// Its permission bits (`mode & 0o7777`), when known.
    pub mode: Option<u32>,
}

/// Why a [`DeniedPath`] could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeniedReason {
    /// The user lacks permission to read it.
    PermissionDenied,
    /// Any other error.
    Unreadable,
}

/// How far a running Scan has got.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    /// Entries seen so far: files, directories, symlinks and others.
    pub files: u64,
    /// On-disk bytes counted so far.
    pub bytes: u64,
    /// The last directory listed, decoded lossily.
    pub current_path: String,
    /// Milliseconds since the Scan started, by the engine's clock.
    pub elapsed_ms: u64,
    /// The scanned Volume's used bytes, as detected when the Scan started:
    /// what `bytes` is shown against. Counted bytes can differ from used, so
    /// the share is only ever "about".
    pub used_bytes: u64,
    /// Early findings that arrived since the last progress message, each a
    /// whole known location sized while the walk goes on. Display only: a
    /// Plan is built from a completed Scan, never from these.
    pub found: Vec<FoundSoFar>,
}

/// One Category's early total, measured at its known locations while the
/// full walk is still running (the emergency fast path). It is display data:
/// the completed Scan replaces it, and no Plan is ever built from it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundSoFar {
    /// The detector's id, or `cache-remainder`, as in [`CategoryResult::id`].
    pub id: &'static str,
    /// The rail screen its Items are listed under.
    pub category: Category,
    /// The detector's label.
    pub label: &'static str,
    /// Its Items and readings, as [`CategoryResult::total_bytes`] sums them.
    pub total_bytes: u64,
    /// False when something inside could not be read or its probe failed,
    /// so `total_bytes` is a lower bound.
    pub size_complete: bool,
}

impl FoundSoFar {
    /// The early total of `result`, or `None` when it found nothing to show:
    /// no bytes, and no Item or reading either.
    pub fn of(result: &CategoryResult) -> Option<Self> {
        if result.total_bytes == 0 && result.items.is_empty() && result.readings.is_empty() {
            return None;
        }
        Some(Self {
            id: result.id,
            category: result.category,
            label: result.label,
            total_bytes: result.total_bytes,
            size_complete: result.error.is_none()
                && result.denied.is_none()
                && result.items.iter().all(|i| i.size_complete),
        })
    }
}

/// One measurement parsed from a probe's output.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeReading {
    /// What was measured.
    pub label: String,
    /// Its size in bytes.
    pub size_bytes: u64,
}

/// Puts `result` into `report`: in place of the Category with the same id,
/// or else after the last one. Nothing else in the report changes, so its
/// `unclaimed_bytes` stays as the Scan's walk measured it.
pub fn upsert_category(report: &mut ScanReport, result: CategoryResult) {
    match report.categories.iter_mut().find(|c| c.id == result.id) {
        Some(slot) => *slot = result,
        None => report.categories.push(result),
    }
}

/// Takes the Category whose id is `id` out of `report`, if it has one.
/// Nothing else in the report changes.
pub fn remove_category(report: &mut ScanReport, id: &str) {
    report.categories.retain(|c| c.id != id);
}

/// Limits how often [`ScanProgress`] is emitted. The caller passes the time,
/// so the throttle reads no clock.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgressThrottle {
    last_ms: Option<u64>,
}

impl ProgressThrottle {
    /// The least time between two emissions, in milliseconds.
    pub const INTERVAL_MS: u64 = 100;

    /// A throttle that has not emitted yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether to emit at `now_ms`: always the first time, then only once
    /// [`INTERVAL_MS`](Self::INTERVAL_MS) has passed since the last emission.
    /// A clock that went backwards never emits. Only an emission is recorded.
    pub fn should_emit(&mut self, now_ms: u64) -> bool {
        let emit = match self.last_ms {
            None => true,
            Some(last) => now_ms >= last.saturating_add(Self::INTERVAL_MS),
        };
        if emit {
            self.last_ms = Some(now_ms);
        }
        emit
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::*;
    use crate::domain::{CleanMethod, Pin, Safety, Staleness, VolumeMount};

    fn item() -> Item {
        Item {
            path: PathBuf::from("/home/u/p/target"),
            category: Category::BuildArtifacts,
            safety: Safety::Regenerates,
            clean: CleanMethod::RemoveTree {
                path: PathBuf::from("/home/u/p/target"),
            },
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
        }
    }

    fn scan_item() -> ScanItem {
        ScanItem {
            item: item(),
            preselected: true,
            protected: false,
            size_complete: false,
            read_only_dirs: false,
            command: item().clean.display(),
        }
    }

    fn category_result() -> CategoryResult {
        CategoryResult {
            id: "cargo-target",
            category: Category::BuildArtifacts,
            label: "Cargo target",
            items: vec![scan_item()],
            readings: vec![ProbeReading {
                label: "images".into(),
                size_bytes: 7,
            }],
            total_bytes: 2055,
            error: None,
            denied: None,
        }
    }

    fn pins() -> PinIndex {
        let mut pins = PinIndex::default();
        pins.insert(
            Path::new("/home/u/p"),
            [
                Pin::Version {
                    tool: "node".into(),
                    version: "20.11.1".into(),
                },
                Pin::Unknown {
                    tool: Some("python".into()),
                },
            ],
        );
        pins.insert(Path::new("/home/u/q"), [Pin::Unknown { tool: None }]);
        pins
    }

    fn report() -> ScanReport {
        ScanReport {
            volume: Volume {
                uuid: "u".into(),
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
            categories: vec![category_result()],
            denied: vec![DeniedPath {
                path: "/root".into(),
                reason: DeniedReason::PermissionDenied,
                uid: Some(0),
                mode: Some(0o700),
            }],
            unclaimed_bytes: 3,
            duration_ms: 42,
            scanned_at: 1_800_000_000,
            snapper_configured: true,
            pins: pins(),
        }
    }

    #[test]
    fn scan_outcome_is_tagged_by_outcome_with_camel_case_fields() {
        let json = serde_json::to_value(ScanOutcome::Completed {
            report: Box::new(report()),
        })
        .unwrap();
        assert_eq!(json["outcome"], "completed");
        let report = &json["report"];
        assert_eq!(report["unclaimedBytes"], 3);
        assert_eq!(report["durationMs"], 42);
        assert_eq!(report["scannedAt"], 1_800_000_000);
        assert_eq!(report["snapperConfigured"], true);
        assert_eq!(
            report["pins"],
            json!({
                "pinned": { "node": { "20.11.1": ["/home/u/p"] } },
                "unknown": { "python": ["/home/u/p"] },
                "unknownAnyTool": ["/home/u/q"],
            })
        );
        assert_eq!(report["volume"]["fsType"], "btrfs");
        assert_eq!(report["volume"]["containsHome"], true);
        assert_eq!(report["categories"][0]["id"], "cargo-target");
        assert_eq!(report["denied"][0]["reason"], "permission-denied");
        assert_eq!(
            report["categories"][0]["items"][0]["command"],
            "rm -rf --one-file-system -- /home/u/p/target"
        );

        let json = serde_json::to_value(ScanOutcome::Cancelled).unwrap();
        assert_eq!(json, json!({ "outcome": "cancelled" }));
    }

    #[test]
    fn rescan_outcome_is_tagged_by_outcome() {
        let json = serde_json::to_value(RescanOutcome::Completed {
            category: category_result(),
        })
        .unwrap();
        assert_eq!(json["outcome"], "completed");
        assert_eq!(json["category"]["id"], "cargo-target");
        assert_eq!(json["category"]["totalBytes"], 2055);

        let json = serde_json::to_value(RescanOutcome::Cancelled).unwrap();
        assert_eq!(json, json!({ "outcome": "cancelled" }));
    }

    #[test]
    fn category_result_serialises_to_camel_case() {
        let json = serde_json::to_value(category_result()).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "category",
                "denied",
                "error",
                "id",
                "items",
                "label",
                "readings",
                "totalBytes"
            ]
        );
        assert_eq!(json["category"], "build-artifacts");
        assert_eq!(json["label"], "Cargo target");
        assert_eq!(
            json["readings"],
            json!([{ "label": "images", "sizeBytes": 7 }])
        );
        assert_eq!(json["error"], serde_json::Value::Null);
    }

    #[test]
    fn category_result_serialises_denied_as_a_kebab_case_reason_or_null() {
        let denied = CategoryResult {
            denied: Some(DeniedReason::PermissionDenied),
            ..category_result()
        };
        let json = serde_json::to_string(&denied).unwrap();
        assert!(json.contains(r#""denied":"permission-denied""#), "{json}");

        let json = serde_json::to_string(&category_result()).unwrap();
        assert!(json.contains(r#""denied":null"#), "{json}");
    }

    #[test]
    fn scan_item_flattens_the_item_beside_its_own_fields() {
        let json = serde_json::to_value(scan_item()).unwrap();
        let mut expected = serde_json::to_value(item()).unwrap();
        let fields = expected.as_object_mut().unwrap();
        fields.insert("preselected".into(), json!(true));
        fields.insert("protected".into(), json!(false));
        fields.insert("sizeComplete".into(), json!(false));
        fields.insert("readOnlyDirs".into(), json!(false));
        fields.insert(
            "command".into(),
            json!("rm -rf --one-file-system -- /home/u/p/target"),
        );
        assert_eq!(json, expected);
        assert!(json.get("item").is_none());
        assert_eq!(json["sizeBytes"], 2048);
    }

    #[test]
    fn denied_path_serialises_with_a_kebab_case_reason() {
        let denied = DeniedPath {
            path: "/root".into(),
            reason: DeniedReason::PermissionDenied,
            uid: Some(0),
            mode: Some(0o700),
        };
        assert_eq!(
            serde_json::to_string(&denied).unwrap(),
            r#"{"path":"/root","reason":"permission-denied","uid":0,"mode":448}"#
        );
        let unknown = DeniedPath {
            path: "/x".into(),
            reason: DeniedReason::Unreadable,
            uid: None,
            mode: None,
        };
        assert_eq!(
            serde_json::to_string(&unknown).unwrap(),
            r#"{"path":"/x","reason":"unreadable","uid":null,"mode":null}"#
        );
    }

    #[test]
    fn scan_progress_serialises_to_camel_case() {
        let progress = ScanProgress {
            files: 12,
            bytes: 4096,
            current_path: "/home/u".into(),
            elapsed_ms: 250,
            used_bytes: 1 << 20,
            found: vec![FoundSoFar::of(&category_result()).unwrap()],
        };
        assert_eq!(
            serde_json::to_string(&progress).unwrap(),
            concat!(
                r#"{"files":12,"bytes":4096,"currentPath":"/home/u","elapsedMs":250,"#,
                r#""usedBytes":1048576,"found":[{"id":"cargo-target","#,
                r#""category":"build-artifacts","label":"Cargo target","#,
                r#""totalBytes":2055,"sizeComplete":false}]}"#
            )
        );
    }

    #[test]
    fn found_so_far_carries_the_total_and_whether_it_is_complete() {
        let complete = CategoryResult {
            items: vec![ScanItem {
                size_complete: true,
                ..scan_item()
            }],
            ..category_result()
        };
        assert_eq!(
            FoundSoFar::of(&complete),
            Some(FoundSoFar {
                id: "cargo-target",
                category: Category::BuildArtifacts,
                label: "Cargo target",
                total_bytes: 2055,
                size_complete: true,
            })
        );
        // An unreadable inside makes the total a lower bound.
        assert!(!FoundSoFar::of(&category_result()).unwrap().size_complete);
        // So does a probe that failed or could not look.
        let failed = CategoryResult {
            error: Some("timed out".into()),
            ..complete.clone()
        };
        assert!(!FoundSoFar::of(&failed).unwrap().size_complete);
        let denied = CategoryResult {
            denied: Some(DeniedReason::PermissionDenied),
            ..complete
        };
        assert!(!FoundSoFar::of(&denied).unwrap().size_complete);
    }

    #[test]
    fn found_so_far_skips_a_category_that_found_nothing() {
        let empty = CategoryResult {
            items: Vec::new(),
            readings: Vec::new(),
            total_bytes: 0,
            ..category_result()
        };
        assert_eq!(FoundSoFar::of(&empty), None);
        // An empty Item still shows: the location exists, at zero bytes.
        let zero = CategoryResult {
            readings: Vec::new(),
            total_bytes: 0,
            ..category_result()
        };
        assert_eq!(FoundSoFar::of(&zero).unwrap().total_bytes, 0);
    }

    #[test]
    fn probe_reading_serialises_to_camel_case() {
        let reading = ProbeReading {
            label: "images".into(),
            size_bytes: 7,
        };
        assert_eq!(
            serde_json::to_string(&reading).unwrap(),
            r#"{"label":"images","sizeBytes":7}"#
        );
    }

    #[test]
    fn upsert_category_replaces_the_category_with_the_same_id() {
        let mut report = report();
        let before = report.clone();
        let fresh = CategoryResult {
            items: Vec::new(),
            total_bytes: 0,
            ..category_result()
        };
        upsert_category(&mut report, fresh.clone());
        assert_eq!(report.categories, [fresh]);
        assert_eq!(report.unclaimed_bytes, before.unclaimed_bytes);
        assert_eq!(report.denied, before.denied);
        assert_eq!(report.pins, before.pins);
    }

    #[test]
    fn upsert_category_appends_an_absent_category() {
        let mut report = report();
        let before = report.clone();
        let snapshots = CategoryResult {
            id: "snapper",
            category: Category::Snapshots,
            label: "Snapper",
            ..category_result()
        };
        upsert_category(&mut report, snapshots.clone());
        assert_eq!(report.categories, [category_result(), snapshots]);
        assert_eq!(report.unclaimed_bytes, before.unclaimed_bytes);
    }

    #[test]
    fn remove_category_takes_out_only_the_category_with_that_id() {
        let mut report = report();
        let before = report.clone();
        let snapshots = CategoryResult {
            id: "snapper",
            category: Category::Snapshots,
            label: "Snapper",
            ..category_result()
        };
        upsert_category(&mut report, snapshots);
        remove_category(&mut report, "snapper");
        assert_eq!(report, before);
        remove_category(&mut report, "absent");
        assert_eq!(report, before);
    }

    #[test]
    fn throttle_emits_first_then_at_most_every_100_ms() {
        let mut throttle = ProgressThrottle::new();
        assert!(throttle.should_emit(0));
        assert!(!throttle.should_emit(99));
        assert!(throttle.should_emit(100));
        assert!(!throttle.should_emit(199));
        assert!(throttle.should_emit(250));
        // 250 was recorded; 349 is not yet 100 ms past it.
        assert!(!throttle.should_emit(349));
        // A clock that went backwards never emits, and records nothing.
        assert!(!throttle.should_emit(10));
        assert!(throttle.should_emit(350));
    }

    #[test]
    fn throttle_first_call_emits_at_any_time() {
        assert!(ProgressThrottle::default().should_emit(5_000));
    }
}
