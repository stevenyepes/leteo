//! The Snapshots screen's view of a `snapshot-list {}` document and an
//! optional `qgroup-show {}` reading: with snapper, one amber Item per
//! snapshot; without it, the raw btrfs listing, read-only.
//!
//! Sizes are exclusive bytes from btrfs quotas, attributed to a snapper
//! snapshot only when the join is unambiguous. They are never guessed: a
//! snapshot whose size is not known has `size_bytes: 0` and
//! `size_complete: false`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{
    Category, CategoryResult, CleanMethod, GateSkipReason, Item, Listing, PrivilegedOp,
    ProtectedSnapshots, QgroupReading, Quotas, Safety, ScanItem, SnapshotListing, SnapshotMeta,
    Staleness, Volume,
};
use crate::adapters::snapper::{parse_snapper_csv, SnapperRow};
use crate::adapters::snapshots::{
    exclusive_by_snapshot, parse_qgroup_show, parse_subvolume_list, SnapshotExclusive,
};

/// The id of the Snapshots Category's result.
pub const SNAPSHOTS_CATEGORY_ID: &str = "snapper";
/// The label of the Snapshots Category's result.
const CATEGORY_LABEL: &str = "Snapper snapshots";
/// The detector id every snapshot Item carries.
const DETECTOR: &str = "snapper";
/// The label every snapshot Item carries.
const ITEM_LABEL: &str = "Snapper snapshot";

/// Why snapshot 0 cannot be selected.
const LIVE_FILESYSTEM: &str = "Snapshot 0 is the live filesystem.";
/// Why the snapshot mounted as `/` cannot be selected.
const RUNNING: &str = "This is the snapshot you are running.";
/// Why the default subvolume's snapshot cannot be selected.
const DEFAULT: &str = "This is the default subvolume.";
/// Why no snapshot can be selected when the helper could not tell which are
/// protected.
const PROTECTED_UNKNOWN: &str = "Leteo could not tell which snapshot is running or default.";
/// Why a snapshot whose config's subvolume is on another Volume cannot be
/// selected.
const OTHER_VOLUME: &str =
    "Its config's subvolume is on another Volume; scan that Volume to delete it.";
/// Why no snapshot can be selected when the scanned Volume is not btrfs.
const NOT_BTRFS: &str =
    "The scanned Volume is not btrfs; scan the Volume this snapshot is on to delete it.";
/// Why a snapshot whose config's Volume is not known cannot be selected.
const PLACEMENT_UNKNOWN: &str = "Leteo can't tell which Volume this config is on.";
/// The only filesystem whose snapper snapshots Leteo deletes.
const BTRFS: &str = "btrfs";
/// What every snapshot Item's path starts with: `snapper:<config>/<number>`
/// (D247).
const SNAPSHOT_PATH_PREFIX: &str = "snapper:";

/// Whether `path` is a snapshot Item's identifier, `snapper:<config>/<n>`
/// (D247), rather than a filesystem path: it names nothing on disk, so it
/// is never lstat'd or resolved, which would read it relative to the
/// working directory.
pub fn is_snapshot_identifier(path: &Path) -> bool {
    path.as_os_str()
        .as_encoded_bytes()
        .starts_with(SNAPSHOT_PATH_PREFIX.as_bytes())
}

/// Where a snapper config's subvolume is, as against the scanned Volume.
///
/// Only a snapshot on the scanned Volume may be selected: the Run reads the
/// space it frees on that Volume, so one elsewhere would be measured on the
/// wrong filesystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigPlacement {
    /// Its subvolume is mounted from the scanned Volume, which is btrfs.
    OnVolume,
    /// Its subvolume is mounted from another filesystem.
    OtherVolume,
    /// The scanned Volume is not btrfs, so it holds no snapshot Leteo
    /// deletes.
    NotBtrfs,
    /// Its subvolume is not known, or the mount table could not be read.
    Unknown,
}

/// A snapper config the listing asked about, and the mount point it
/// snapshots.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapperConfig {
    /// The config's name.
    pub config: String,
    /// Its `SUBVOLUME`; `None` when it could not be read (see
    /// [`ConfigListing::subvolume`](super::ConfigListing::subvolume)).
    pub subvolume: Option<String>,
}

/// What the Snapshots screen shows.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "source",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum SnapshotsView {
    /// Snapper is configured: its snapshots, as selectable Items.
    Snapper {
        /// [`Category::Snapshots`], id `snapper`: one Item per snapshot of
        /// every config that listed.
        category: CategoryResult,
        /// The configs whose `snapper list` failed or did not parse; shown,
        /// never hidden.
        failed: Vec<FailedTarget>,
        /// What the qgroup reading said, which tells why sizes are or are
        /// not known.
        quotas: QuotaState,
        /// Every config of the listing, in its order, listed or failed
        /// (D277).
        configs: Vec<SnapperConfig>,
    },
    /// No snapper: each btrfs filesystem's snapshot subvolumes, read-only.
    Btrfs {
        /// One entry per btrfs filesystem, in the document's order.
        filesystems: Vec<RawFilesystem>,
    },
}

/// What one listing of the snapshots gave back.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum SnapshotsOutcome {
    /// The helper listed the snapshots.
    Listed {
        /// What the Snapshots screen shows.
        view: SnapshotsView,
    },
    /// Nothing was listed: the helper is missing, or polkit dismissed or
    /// denied the listing's launch.
    Skipped {
        /// Why.
        reason: GateSkipReason,
    },
}

/// What one listing's Gate runs as root, shown on its card before it is
/// answered: the launch argv, then each op that launch is given, in order.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListingGate {
    /// The argv that starts the helper as root.
    pub launch: Vec<String>,
    /// The ops one listing may launch, each in its own launch, in order.
    pub ops: Vec<PrivilegedOp>,
}

/// A snapper config that could not be listed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedTarget {
    /// The config's name.
    pub target: String,
    /// The exit status of `snapper list`; `None` when it was killed by a
    /// signal, or when it exited 0 but its output did not parse.
    pub status: Option<i32>,
    /// Its stderr, or why its output did not parse.
    pub stderr: String,
}

/// What the qgroup reading said about btrfs quotas, across every filesystem.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum QuotaState {
    /// Quotas are on for at least one filesystem and every reading parsed.
    On {
        /// btrfs warned on some filesystem that its qgroup data is
        /// inconsistent, so sizes may be stale.
        inconsistent: bool,
    },
    /// Quotas are on for no filesystem, so no snapshot has a size.
    Off,
    /// There is no qgroup reading.
    Unread,
    /// A filesystem's reading failed or did not parse, so no snapshot has a
    /// size.
    Failed {
        /// Each failure, one per line, prefixed by its mount point.
        stderr: String,
    },
}

/// One btrfs filesystem's snapshot subvolumes, without snapper.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawFilesystem {
    /// Where it is mounted.
    pub mount: String,
    /// Its filesystem UUID.
    pub uuid: String,
    /// Its snapshot subvolumes, or why they could not be listed.
    pub listing: RawListing,
}

/// The snapshot subvolumes of one btrfs filesystem, or why they could not be
/// listed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum RawListing {
    /// `btrfs subvolume list -s` listed and its output parsed.
    Listed {
        /// Its snapshot subvolumes, in btrfs's order.
        subvolumes: Vec<RawSubvolume>,
    },
    /// It failed, or its output did not parse.
    Failed {
        /// Its exit status; `None` when it was killed by a signal, or when it
        /// exited 0 but its output did not parse.
        status: Option<i32>,
        /// Its stderr, or why its output did not parse.
        stderr: String,
    },
}

/// One snapshot subvolume as the raw btrfs listing shows it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawSubvolume {
    /// The btrfs subvolume ID.
    pub id: u64,
    /// Its path relative to the filesystem's top level.
    pub path: String,
}

/// The Snapshots screen's view of `listing`, with exclusive sizes from
/// `qgroups` when they can be attributed.
///
/// With snapper, each row of each config that listed becomes one
/// [`Category::Snapshots`] Item: `YourCall`, never pre-selected, removed by
/// `SnapperDelete` of exactly its number. Snapshot 0, the running snapshot
/// and the default subvolume's snapshot are unavailable, each with its own
/// reason, checked in that order; when `protected` is unknown every snapshot
/// is. A config whose listing failed or did not parse is in `failed`, and the
/// others still list. Items are sorted largest first, then by config and
/// number.
///
/// A snapshot's exclusive bytes are known only when every filesystem's
/// reading parsed and none failed, exactly one entry across the filesystems
/// with quotas on has its number, and no other config could hold that
/// number: either the listing has one config, or every config listed and
/// only this one holds it. Otherwise its size is `0` and incomplete.
///
/// A snapshot whose config is not [`ConfigPlacement::OnVolume`] in
/// `placements`, or is missing from it, is listed but unavailable, with the
/// reason its placement gives, after the protected reasons.
///
/// Without snapper, each filesystem's listing is parsed into its snapshot
/// subvolumes, and there are no Items.
pub fn snapshots_view(
    listing: &SnapshotListing,
    qgroups: Option<&QgroupReading>,
    placements: &BTreeMap<String, ConfigPlacement>,
) -> SnapshotsView {
    match listing {
        SnapshotListing::Snapper { configs, protected } => {
            let mut failed = Vec::new();
            let mut listed: Vec<(&str, Vec<SnapperRow>)> = Vec::new();
            for config in configs {
                match &config.listing {
                    Listing::Listed { output } => match parse_snapper_csv(output) {
                        Ok(rows) => listed.push((config.config.as_str(), rows)),
                        Err(e) => failed.push(FailedTarget {
                            target: config.config.clone(),
                            status: None,
                            stderr: e.to_string(),
                        }),
                    },
                    Listing::Failed { status, stderr } => failed.push(FailedTarget {
                        target: config.config.clone(),
                        status: *status,
                        stderr: stderr.clone(),
                    }),
                }
            }
            let (quotas, entries) = read_quotas(qgroups);
            let mut holders: BTreeMap<u32, usize> = BTreeMap::new();
            for (_, rows) in &listed {
                for row in rows {
                    *holders.entry(row.number).or_default() += 1;
                }
            }
            let sole_config = configs.len() == 1;
            let every_config_listed = failed.is_empty();
            let mut items: Vec<ScanItem> = listed
                .into_iter()
                .flat_map(|(config, rows)| rows.into_iter().map(move |row| (config, row)))
                .map(|(config, row)| {
                    let unambiguous = sole_config
                        || (every_config_listed && holders.get(&row.number) == Some(&1));
                    let exclusive = entries
                        .as_deref()
                        .filter(|_| unambiguous)
                        .and_then(|entries| exclusive_bytes(entries, row.number));
                    let placement = placements
                        .get(config)
                        .copied()
                        .unwrap_or(ConfigPlacement::Unknown);
                    snapshot_item(config, row, protected, placement, exclusive)
                })
                .collect();
            items.sort_by(|a, b| {
                b.item
                    .size_bytes
                    .cmp(&a.item.size_bytes)
                    .then_with(|| order_key(a).cmp(&order_key(b)))
            });
            let total_bytes = items
                .iter()
                .map(|i| i.item.size_bytes)
                .fold(0, u64::saturating_add);
            SnapshotsView::Snapper {
                category: CategoryResult {
                    id: SNAPSHOTS_CATEGORY_ID,
                    category: Category::Snapshots,
                    label: CATEGORY_LABEL,
                    items,
                    readings: Vec::new(),
                    total_bytes,
                    error: None,
                    denied: None,
                },
                failed,
                quotas,
                configs: configs
                    .iter()
                    .map(|c| SnapperConfig {
                        config: c.config.clone(),
                        subvolume: c.subvolume.clone(),
                    })
                    .collect(),
            }
        }
        SnapshotListing::Btrfs { filesystems } => SnapshotsView::Btrfs {
            filesystems: filesystems
                .iter()
                .map(|fs| RawFilesystem {
                    mount: fs.mount.clone(),
                    uuid: fs.uuid.clone(),
                    listing: raw_listing(&fs.listing),
                })
                .collect(),
        },
    }
}

/// The quota state of `qgroups`, and every snapshot subvolume with its
/// exclusive bytes when the reading can be used for sizes: quotas on for at
/// least one filesystem, and no filesystem failed or unparseable.
fn read_quotas(qgroups: Option<&QgroupReading>) -> (QuotaState, Option<Vec<SnapshotExclusive>>) {
    let Some(reading) = qgroups else {
        return (QuotaState::Unread, None);
    };
    let mut entries = Vec::new();
    let mut failures = Vec::new();
    let mut any_on = false;
    let mut any_inconsistent = false;
    for fs in &reading.filesystems {
        match &fs.quotas {
            Quotas::Off => {}
            Quotas::On {
                qgroups,
                subvolumes,
                inconsistent,
            } => {
                any_on = true;
                any_inconsistent |= *inconsistent;
                match (parse_qgroup_show(qgroups), parse_subvolume_list(subvolumes)) {
                    (Ok(qgroups), Ok(subvolumes)) => {
                        entries.extend(exclusive_by_snapshot(&qgroups, &subvolumes));
                    }
                    (Err(e), _) | (_, Err(e)) => failures.push(format!("{}: {e}", fs.mount)),
                }
            }
            Quotas::Failed { stderr, .. } => {
                failures.push(format!("{}: {}", fs.mount, stderr.trim()));
            }
        }
    }
    if !failures.is_empty() {
        (
            QuotaState::Failed {
                stderr: failures.join("\n"),
            },
            None,
        )
    } else if any_on {
        (
            QuotaState::On {
                inconsistent: any_inconsistent,
            },
            Some(entries),
        )
    } else {
        (QuotaState::Off, None)
    }
}

/// The exclusive bytes of the one entry whose snapper number is `number`, or
/// `None` when no entry or more than one has it.
fn exclusive_bytes(entries: &[SnapshotExclusive], number: u32) -> Option<u64> {
    let mut matching = entries.iter().filter(|e| e.snapper_number == Some(number));
    match (matching.next(), matching.next()) {
        (Some(entry), None) => entry.exclusive_bytes,
        _ => None,
    }
}

/// The config and number of a snapshot Item, which order Items of one size.
fn order_key(item: &ScanItem) -> Option<(&str, u32)> {
    item.item
        .snapshot
        .as_ref()
        .map(|m| (m.config.as_str(), m.number))
}

/// Where each snapper config of `listing` is, as against `volume`, the
/// scanned Volume, with `mount_points` the mount points of the live mount
/// table, or `None` when it could not be read.
///
/// Every config is [`ConfigPlacement::NotBtrfs`] when `volume` is not btrfs.
/// Otherwise a config's subvolume belongs to the deepest mount point that
/// holds it: the config is [`ConfigPlacement::OnVolume`] when that is one of
/// `volume`'s mounts and [`ConfigPlacement::OtherVolume`] when it is not. A
/// config with no subvolume, or none to resolve it against, is
/// [`ConfigPlacement::Unknown`]. A btrfs listing has no config.
pub fn config_placements(
    listing: &SnapshotListing,
    volume: &Volume,
    mount_points: Option<&[String]>,
) -> BTreeMap<String, ConfigPlacement> {
    let SnapshotListing::Snapper { configs, .. } = listing else {
        return BTreeMap::new();
    };
    configs
        .iter()
        .map(|config| {
            let placement = if volume.fs_type != BTRFS {
                ConfigPlacement::NotBtrfs
            } else {
                match (config.subvolume.as_deref(), mount_points) {
                    (Some(subvolume), Some(points)) => match deepest_mount(subvolume, points) {
                        Some(mount) if volume.mounts.iter().any(|m| m.target == mount) => {
                            ConfigPlacement::OnVolume
                        }
                        Some(_) => ConfigPlacement::OtherVolume,
                        None => ConfigPlacement::Unknown,
                    },
                    _ => ConfigPlacement::Unknown,
                }
            };
            (config.config.clone(), placement)
        })
        .collect()
}

/// The deepest of `points` that holds `path`, component by component, so
/// `/home` holds `/home/a` but not `/homes`.
fn deepest_mount<'a>(path: &str, points: &'a [String]) -> Option<&'a str> {
    points
        .iter()
        .filter(|point| Path::new(path).starts_with(point.as_str()))
        .max_by_key(|point| Path::new(point.as_str()).components().count())
        .map(String::as_str)
}

/// Why snapshot `number` of a config at `placement` cannot be selected, if
/// it cannot.
fn unavailable(
    number: u32,
    protected: &ProtectedSnapshots,
    placement: ConfigPlacement,
) -> Option<&'static str> {
    if number == 0 {
        return Some(LIVE_FILESYSTEM);
    }
    let protected = match protected {
        ProtectedSnapshots::Known { running, .. } if running.contains(&number) => Some(RUNNING),
        ProtectedSnapshots::Known { default, .. } if *default == Some(number) => Some(DEFAULT),
        ProtectedSnapshots::Known { .. } => None,
        ProtectedSnapshots::Unknown { .. } => Some(PROTECTED_UNKNOWN),
    };
    protected.or(match placement {
        ConfigPlacement::OnVolume => None,
        ConfigPlacement::OtherVolume => Some(OTHER_VOLUME),
        ConfigPlacement::NotBtrfs => Some(NOT_BTRFS),
        ConfigPlacement::Unknown => Some(PLACEMENT_UNKNOWN),
    })
}

/// The Item of one snapper row of `config`.
fn snapshot_item(
    config: &str,
    row: SnapperRow,
    protected: &ProtectedSnapshots,
    placement: ConfigPlacement,
    exclusive: Option<u64>,
) -> ScanItem {
    let clean = CleanMethod::Privileged {
        op: PrivilegedOp::SnapperDelete {
            config: config.to_string(),
            ids: vec![row.number],
        },
    };
    let item = Item {
        path: PathBuf::from(format!("{SNAPSHOT_PATH_PREFIX}{config}/{}", row.number)),
        category: Category::Snapshots,
        safety: Safety::YourCall,
        clean,
        size_bytes: exclusive.unwrap_or(0),
        staleness: Staleness::Unknown,
        orphaned: false,
        project: None,
        detector: DETECTOR,
        label: ITEM_LABEL,
        recurrence_tip: None,
        note: None,
        owner: None,
        unavailable: unavailable(row.number, protected, placement),
        toolchain: None,
        snapshot: Some(SnapshotMeta {
            config: config.to_string(),
            number: row.number,
            kind: row.kind,
            date: row.date,
            description: row.description,
            cleanup: row.cleanup,
            pre_number: row.pre_number,
        }),
        game: None,
        agent_worktree: None,
    };
    ScanItem {
        preselected: false,
        protected: false,
        size_complete: exclusive.is_some(),
        read_only_dirs: false,
        command: item.clean.display(),
        item,
    }
}

/// The raw btrfs view of one filesystem's `btrfs subvolume list -s`.
fn raw_listing(listing: &Listing) -> RawListing {
    match listing {
        Listing::Listed { output } => match parse_subvolume_list(output) {
            Ok(subvolumes) => RawListing::Listed {
                subvolumes: subvolumes
                    .into_iter()
                    .map(|s| RawSubvolume {
                        id: s.id,
                        path: s.path,
                    })
                    .collect(),
            },
            Err(e) => RawListing::Failed {
                status: None,
                stderr: e.to_string(),
            },
        },
        Listing::Failed { status, stderr } => RawListing::Failed {
            status: *status,
            stderr: stderr.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::domain::{ConfigListing, FilesystemListing, FilesystemQgroups, QuotaCapture};

    #[test]
    fn a_snapshot_identifier_is_only_a_snapper_prefixed_path() {
        for path in ["snapper:root/5", "snapper:home/412", "snapper:"] {
            assert!(is_snapshot_identifier(Path::new(path)), "{path}");
        }
        for path in [
            "/snapper:root/5",
            "./snapper:root/5",
            "snapper/root/5",
            "Snapper:root/5",
            "/home/user/snapper:root",
            "",
        ] {
            assert!(!is_snapshot_identifier(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn every_snapshot_item_path_is_a_snapshot_identifier() {
        let listing = snapper(
            vec![listed("root", ROOT_CSV), listed("home", HOME_CSV)],
            known(&[], None),
        );
        let (category, _, _) = parts(view_on_volume(&listing, None));
        assert!(!category.items.is_empty());
        for item in &category.items {
            assert!(
                is_snapshot_identifier(&item.item.path),
                "{:?}",
                item.item.path
            );
        }
    }

    const ROOT_CSV: &str = "\
number,date,description,cleanup,type,pre-number
0,,current,,single,
1,2026-10-01 09:12:44,first root filesystem,,single,
412,2026-10-14 18:03:10,pacman -Syu,number,pre,
413,2026-10-14 18:05:52,pacman -Syu,number,post,412
";

    const HOME_CSV: &str = "\
number,date,description,cleanup,type,pre-number
0,,current,,single,
412,2026-10-22 10:00:00,timeline,timeline,single,
";

    const ROOT_SUBVOLUMES: &str = "\
ID 259 gen 1310 cgen 1204 top level 258 otime 2026-10-01 09:12:44 path @snapshots/1/snapshot
ID 660 gen 1402 cgen 1398 top level 258 otime 2026-10-14 18:03:10 path @snapshots/412/snapshot
ID 661 gen 1405 cgen 1403 top level 258 otime 2026-10-14 18:05:52 path @snapshots/413/snapshot
";

    const ROOT_QGROUPS: &str = "\
Qgroupid    Referenced    Exclusive   Max exclusive   Path
--------    ----------    ---------   -------------   ----
0/5              16384        16384            none   <toplevel>
0/259       8530116608    604110848            none   @snapshots/1/snapshot
0/660       8801423360     46133248            none   @snapshots/412/snapshot
0/661       8801488896       180224            none   @snapshots/413/snapshot
";

    const HOME_SUBVOLUMES: &str = "\
ID 865 gen 1597 cgen 1595 top level 264 otime 2026-10-22 10:00:00 path @home/.snapshots/412/snapshot
";

    const HOME_QGROUPS: &str = "\
Qgroupid    Referenced    Exclusive   Max exclusive   Path
--------    ----------    ---------   -------------   ----
0/865      47912960000     73334784            none   @home/.snapshots/412/snapshot
";

    const SUBVOLUME_LIST: &str = include_str!("../adapters/fixtures/btrfs-subvolume-list-s.txt");
    const QUOTAS_OFF: &str = include_str!("../adapters/fixtures/btrfs-qgroup-quotas-off.txt");
    const ROOT_FIXTURE: &str = include_str!("../adapters/fixtures/snapper-csv-root.txt");
    const HOME_FIXTURE: &str = include_str!("../adapters/fixtures/snapper-csv-home.txt");

    fn listed(config: &str, output: &str) -> ConfigListing {
        ConfigListing {
            config: config.into(),
            listing: Listing::Listed {
                output: output.into(),
            },
            subvolume: Some(if config == "root" { "/" } else { "/home" }.into()),
        }
    }

    /// The view of `listing` with every config on the scanned Volume.
    fn view_on_volume(listing: &SnapshotListing, qgroups: Option<&QgroupReading>) -> SnapshotsView {
        let SnapshotListing::Snapper { configs, .. } = listing else {
            return snapshots_view(listing, qgroups, &BTreeMap::new());
        };
        let placements = configs
            .iter()
            .map(|c| (c.config.clone(), ConfigPlacement::OnVolume))
            .collect();
        snapshots_view(listing, qgroups, &placements)
    }

    fn known(running: &[u32], default: Option<u32>) -> ProtectedSnapshots {
        ProtectedSnapshots::Known {
            running: running.to_vec(),
            default,
        }
    }

    fn snapper(configs: Vec<ConfigListing>, protected: ProtectedSnapshots) -> SnapshotListing {
        SnapshotListing::Snapper { configs, protected }
    }

    fn on(mount: &str, qgroups: &str, subvolumes: &str) -> FilesystemQgroups {
        FilesystemQgroups {
            mount: mount.into(),
            uuid: format!("uuid-of-{mount}"),
            quotas: Quotas::On {
                qgroups: qgroups.into(),
                subvolumes: subvolumes.into(),
                inconsistent: false,
            },
        }
    }

    fn reading(filesystems: Vec<FilesystemQgroups>) -> QgroupReading {
        QgroupReading { filesystems }
    }

    fn root_on() -> QgroupReading {
        reading(vec![on("/", ROOT_QGROUPS, ROOT_SUBVOLUMES)])
    }

    /// The parts of a snapper view, after checking the invariants every
    /// snapshot Item holds.
    fn parts(view: SnapshotsView) -> (CategoryResult, Vec<FailedTarget>, QuotaState) {
        let SnapshotsView::Snapper {
            category,
            failed,
            quotas,
            ..
        } = view
        else {
            panic!("expected the snapper view, got {view:?}");
        };
        for scan_item in &category.items {
            let item = &scan_item.item;
            let meta = item
                .snapshot
                .as_ref()
                .expect("a snapshot Item has its meta");
            assert!(!scan_item.preselected, "{:?} is preselected", item.path);
            assert!(!scan_item.protected, "{:?} is protected", item.path);
            assert_eq!(item.safety, Safety::YourCall);
            assert_eq!(item.category, Category::Snapshots);
            assert_eq!(
                item.clean,
                CleanMethod::Privileged {
                    op: PrivilegedOp::SnapperDelete {
                        config: meta.config.clone(),
                        ids: vec![meta.number],
                    },
                }
            );
            assert_eq!(scan_item.command, item.clean.display());
            assert_eq!(item.staleness, Staleness::Unknown);
            assert_eq!(item.detector, "snapper");
            assert_eq!(item.label, "Snapper snapshot");
            if !scan_item.size_complete {
                assert_eq!(item.size_bytes, 0, "{:?} has a guessed size", item.path);
            }
        }
        (category, failed, quotas)
    }

    fn item<'a>(category: &'a CategoryResult, config: &str, number: u32) -> &'a ScanItem {
        let path = PathBuf::from(format!("snapper:{config}/{number}"));
        category
            .items
            .iter()
            .find(|i| i.item.path == path)
            .unwrap_or_else(|| panic!("no Item {path:?}"))
    }

    /// Each Item's size, or `None` when it is not known.
    fn size(category: &CategoryResult, config: &str, number: u32) -> Option<u64> {
        let i = item(category, config, number);
        i.size_complete.then_some(i.item.size_bytes)
    }

    #[test]
    fn quotas_on_give_exclusive_sizes_and_protect_0_running_and_default() {
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], known(&[1], Some(1))),
            Some(&root_on()),
        );
        let (category, failed, quotas) = parts(view);
        assert_eq!(category.id, "snapper");
        assert_eq!(category.label, "Snapper snapshots");
        assert_eq!(category.category, Category::Snapshots);
        assert_eq!(category.items.len(), 4);
        assert!(failed.is_empty());
        assert_eq!(
            quotas,
            QuotaState::On {
                inconsistent: false
            }
        );

        let s412 = item(&category, "root", 412);
        assert_eq!(s412.item.unavailable, None);
        assert!(s412.size_complete);
        assert_eq!(s412.item.size_bytes, 46_133_248);
        assert_eq!(s412.command, "/usr/bin/snapper --config root delete 412");
        let s413 = item(&category, "root", 413);
        assert_eq!(s413.item.unavailable, None);
        assert!(s413.size_complete);
        assert_eq!(s413.item.size_bytes, 180_224);
        assert_eq!(s413.command, "/usr/bin/snapper --config root delete 413");
        assert_eq!(
            s413.item.snapshot,
            Some(SnapshotMeta {
                config: "root".into(),
                number: 413,
                kind: "post".into(),
                date: "2026-10-14 18:05:52".into(),
                description: "pacman -Syu".into(),
                cleanup: "number".into(),
                pre_number: Some(412),
            })
        );

        assert_eq!(
            item(&category, "root", 0).item.unavailable,
            Some("Snapshot 0 is the live filesystem.")
        );
        assert!(!item(&category, "root", 0).size_complete);
        // Running wins over default when both name the same snapshot.
        assert_eq!(
            item(&category, "root", 1).item.unavailable,
            Some("This is the snapshot you are running.")
        );
        assert_eq!(size(&category, "root", 1), Some(604_110_848));

        assert_eq!(category.total_bytes, 604_110_848 + 46_133_248 + 180_224);
        let order: Vec<u32> = category
            .items
            .iter()
            .filter_map(|i| i.item.snapshot.as_ref().map(|m| m.number))
            .collect();
        assert_eq!(order, [1, 412, 413, 0], "largest first, then by number");
    }

    #[test]
    fn running_and_default_apart_give_three_protected_rows_with_distinct_reasons() {
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], known(&[412], Some(1))),
            Some(&root_on()),
        );
        let (category, _, _) = parts(view);
        let reasons: Vec<Option<&str>> = [0, 412, 1, 413]
            .iter()
            .map(|&n| item(&category, "root", n).item.unavailable)
            .collect();
        assert_eq!(
            reasons,
            [Some(LIVE_FILESYSTEM), Some(RUNNING), Some(DEFAULT), None]
        );
        assert_ne!(LIVE_FILESYSTEM, RUNNING);
        assert_ne!(RUNNING, DEFAULT);
        assert_ne!(LIVE_FILESYSTEM, DEFAULT);
    }

    #[test]
    fn several_running_snapshots_are_all_protected() {
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], known(&[412, 413], None)),
            None,
        );
        let (category, _, _) = parts(view);
        assert_eq!(item(&category, "root", 1).item.unavailable, None);
        assert_eq!(item(&category, "root", 412).item.unavailable, Some(RUNNING));
        assert_eq!(item(&category, "root", 413).item.unavailable, Some(RUNNING));
    }

    #[test]
    fn protected_unknown_makes_every_snapshot_unavailable() {
        let protected = ProtectedSnapshots::Unknown {
            reason: "findmnt failed".into(),
        };
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], protected),
            Some(&root_on()),
        );
        let (category, _, _) = parts(view);
        assert_eq!(category.items.len(), 4);
        assert_eq!(
            item(&category, "root", 0).item.unavailable,
            Some(LIVE_FILESYSTEM)
        );
        for n in [1, 412, 413] {
            assert_eq!(
                item(&category, "root", n).item.unavailable,
                Some("Leteo could not tell which snapshot is running or default."),
                "snapshot {n}"
            );
        }
    }

    #[test]
    fn quotas_off_give_no_size() {
        let off = reading(vec![FilesystemQgroups {
            mount: "/".into(),
            uuid: "u".into(),
            quotas: Quotas::Off,
        }]);
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], known(&[], None)),
            Some(&off),
        );
        let (category, _, quotas) = parts(view);
        assert_eq!(quotas, QuotaState::Off);
        assert!(category.items.iter().all(|i| !i.size_complete));
        assert_eq!(category.total_bytes, 0);
    }

    #[test]
    fn a_missing_reading_gives_no_size() {
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], known(&[], None)),
            None,
        );
        let (category, _, quotas) = parts(view);
        assert_eq!(quotas, QuotaState::Unread);
        assert!(category.items.iter().all(|i| !i.size_complete));
    }

    #[test]
    fn a_failed_reading_gives_no_size_even_beside_one_that_read() {
        let failed = FilesystemQgroups {
            mount: "/home".into(),
            uuid: "u".into(),
            quotas: Quotas::Failed {
                capture: QuotaCapture::Qgroups,
                status: Some(1),
                stderr: QUOTAS_OFF.replace("quotas not enabled", "permission denied"),
            },
        };
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], known(&[], None)),
            Some(&reading(vec![
                on("/", ROOT_QGROUPS, ROOT_SUBVOLUMES),
                failed,
            ])),
        );
        let (category, _, quotas) = parts(view);
        assert_eq!(
            quotas,
            QuotaState::Failed {
                stderr: "/home: ERROR: can't list qgroups: permission denied".into()
            }
        );
        assert!(category.items.iter().all(|i| !i.size_complete));
    }

    #[test]
    fn an_unparseable_reading_fails_instead_of_sizing() {
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], known(&[], None)),
            Some(&reading(vec![on(
                "/",
                "not a qgroup table",
                ROOT_SUBVOLUMES,
            )])),
        );
        let (category, _, quotas) = parts(view);
        assert!(matches!(quotas, QuotaState::Failed { ref stderr } if stderr.starts_with("/: ")));
        assert!(category.items.iter().all(|i| !i.size_complete));
    }

    #[test]
    fn inconsistent_quotas_still_size_but_say_so() {
        let mut r = root_on();
        if let Quotas::On { inconsistent, .. } = &mut r.filesystems[0].quotas {
            *inconsistent = true;
        }
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], known(&[], None)),
            Some(&r),
        );
        let (category, _, quotas) = parts(view);
        assert_eq!(quotas, QuotaState::On { inconsistent: true });
        assert_eq!(size(&category, "root", 412), Some(46_133_248));
    }

    #[test]
    fn a_number_two_configs_hold_gets_no_size() {
        let configs = vec![listed("root", ROOT_CSV), listed("home", HOME_CSV)];
        // Only root's filesystem has quotas on: one entry, but two holders.
        let view = view_on_volume(
            &snapper(configs.clone(), known(&[], None)),
            Some(&root_on()),
        );
        let (category, _, _) = parts(view);
        assert_eq!(size(&category, "root", 412), None);
        assert_eq!(size(&category, "home", 412), None);
        assert_eq!(size(&category, "root", 413), Some(180_224));

        // Both filesystems have quotas on: two entries hold 412.
        let both = reading(vec![
            on("/", ROOT_QGROUPS, ROOT_SUBVOLUMES),
            on("/home", HOME_QGROUPS, HOME_SUBVOLUMES),
        ]);
        let view = view_on_volume(&snapper(configs, known(&[], None)), Some(&both));
        let (category, _, _) = parts(view);
        assert_eq!(size(&category, "root", 412), None);
        assert_eq!(size(&category, "home", 412), None);
        assert_eq!(size(&category, "root", 413), Some(180_224));
    }

    #[test]
    fn one_config_with_a_number_on_two_filesystems_gets_no_size() {
        let both = reading(vec![
            on("/", ROOT_QGROUPS, ROOT_SUBVOLUMES),
            on("/home", HOME_QGROUPS, HOME_SUBVOLUMES),
        ]);
        let view = view_on_volume(
            &snapper(vec![listed("root", ROOT_CSV)], known(&[], None)),
            Some(&both),
        );
        let (category, _, _) = parts(view);
        assert_eq!(size(&category, "root", 412), None);
        assert_eq!(size(&category, "root", 413), Some(180_224));
    }

    #[test]
    fn a_failed_config_is_listed_beside_one_that_listed() {
        let configs = vec![
            listed("root", ROOT_CSV),
            ConfigListing {
                config: "home".into(),
                listing: Listing::Failed {
                    status: Some(1),
                    stderr: "Unknown config.".into(),
                },
                subvolume: Some("/home".into()),
            },
            listed("broken", "not,a,snapper,table\n"),
        ];
        let view = view_on_volume(&snapper(configs, known(&[], None)), Some(&root_on()));
        let (category, failed, _) = parts(view);
        assert_eq!(category.items.len(), 4);
        assert!(category.items.iter().all(|i| i
            .item
            .snapshot
            .as_ref()
            .is_some_and(|m| m.config == "root")));
        assert_eq!(
            failed,
            [
                FailedTarget {
                    target: "home".into(),
                    status: Some(1),
                    stderr: "Unknown config.".into(),
                },
                FailedTarget {
                    target: "broken".into(),
                    status: None,
                    stderr: "snapper printed no number column".into(),
                },
            ]
        );
        // A config that did not list may hold any number, so none is sized.
        assert!(category.items.iter().all(|i| !i.size_complete));
    }

    #[test]
    fn every_config_is_kept_with_its_subvolume_in_listing_order() {
        let configs = vec![
            listed("root", ROOT_FIXTURE),
            ConfigListing {
                config: "backup".into(),
                listing: Listing::Failed {
                    status: Some(1),
                    stderr: "Unknown config.".into(),
                },
                subvolume: None,
            },
            listed("home", HOME_FIXTURE),
        ];
        let view = view_on_volume(&snapper(configs, known(&[], None)), None);
        let SnapshotsView::Snapper { configs, .. } = &view else {
            panic!("expected the snapper view, got {view:?}");
        };
        assert_eq!(
            configs,
            &[
                SnapperConfig {
                    config: "root".into(),
                    subvolume: Some("/".into()),
                },
                SnapperConfig {
                    config: "backup".into(),
                    subvolume: None,
                },
                SnapperConfig {
                    config: "home".into(),
                    subvolume: Some("/home".into()),
                },
            ]
        );
        assert_eq!(
            serde_json::to_value(&view).unwrap()["configs"],
            json!([
                { "config": "root", "subvolume": "/" },
                { "config": "backup", "subvolume": null },
                { "config": "home", "subvolume": "/home" },
            ])
        );
    }

    #[test]
    fn the_btrfs_source_gives_raw_subvolumes_and_no_items() {
        let listing = SnapshotListing::Btrfs {
            filesystems: vec![
                FilesystemListing {
                    mount: "/".into(),
                    uuid: "u1".into(),
                    listing: Listing::Listed {
                        output: SUBVOLUME_LIST.into(),
                    },
                },
                FilesystemListing {
                    mount: "/data".into(),
                    uuid: "u2".into(),
                    listing: Listing::Failed {
                        status: Some(1),
                        stderr: "ERROR: not a btrfs filesystem".into(),
                    },
                },
                FilesystemListing {
                    mount: "/srv".into(),
                    uuid: "u3".into(),
                    listing: Listing::Listed {
                        output: "garbage\n".into(),
                    },
                },
            ],
        };
        let SnapshotsView::Btrfs { filesystems } = view_on_volume(&listing, Some(&root_on()))
        else {
            panic!("expected the btrfs view");
        };
        assert_eq!(filesystems.len(), 3);
        assert_eq!(filesystems[0].mount, "/");
        assert_eq!(filesystems[0].uuid, "u1");
        let RawListing::Listed { subvolumes } = &filesystems[0].listing else {
            panic!("expected / to list");
        };
        assert_eq!(subvolumes.len(), 9);
        assert_eq!(
            subvolumes[0],
            RawSubvolume {
                id: 259,
                path: "@snapshots/1/snapshot".into()
            }
        );
        assert_eq!(subvolumes[8].path, "@backups/before kernel 6.17");
        assert_eq!(
            filesystems[1].listing,
            RawListing::Failed {
                status: Some(1),
                stderr: "ERROR: not a btrfs filesystem".into()
            }
        );
        assert!(matches!(
            filesystems[2].listing,
            RawListing::Failed { status: None, .. }
        ));
    }

    #[test]
    fn the_view_serialises_with_tags_and_camel_case_keys() {
        let view = view_on_volume(
            &snapper(vec![listed("root", HOME_CSV)], known(&[], None)),
            None,
        );
        let value = serde_json::to_value(&view).unwrap();
        assert_eq!(value["source"], "snapper");
        assert_eq!(value["quotas"], json!({ "state": "unread" }));
        assert_eq!(value["failed"], json!([]));
        let first = &value["category"]["items"][0];
        assert_eq!(first["path"], "snapper:root/0");
        assert_eq!(first["sizeComplete"], false);
        assert_eq!(first["snapshot"]["preNumber"], json!(null));

        let failed = serde_json::to_value(QuotaState::Failed { stderr: "x".into() }).unwrap();
        assert_eq!(failed, json!({ "state": "failed", "stderr": "x" }));
        let btrfs = SnapshotsView::Btrfs {
            filesystems: vec![RawFilesystem {
                mount: "/".into(),
                uuid: "u".into(),
                listing: RawListing::Listed {
                    subvolumes: vec![RawSubvolume {
                        id: 259,
                        path: "p".into(),
                    }],
                },
            }],
        };
        assert_eq!(
            serde_json::to_value(&btrfs).unwrap(),
            json!({
                "source": "btrfs",
                "filesystems": [{
                    "mount": "/",
                    "uuid": "u",
                    "listing": { "state": "listed", "subvolumes": [{ "id": 259, "path": "p" }] },
                }],
            })
        );
    }

    #[test]
    fn an_outcome_serialises_tagged_by_state() {
        let listed = SnapshotsOutcome::Listed {
            view: SnapshotsView::Btrfs {
                filesystems: Vec::new(),
            },
        };
        assert_eq!(
            serde_json::to_value(&listed).unwrap(),
            json!({ "state": "listed", "view": { "source": "btrfs", "filesystems": [] } })
        );
        let skipped = SnapshotsOutcome::Skipped {
            reason: GateSkipReason::HelperMissing,
        };
        assert_eq!(
            serde_json::to_value(&skipped).unwrap(),
            json!({ "state": "skipped", "reason": "helper-missing" })
        );
    }

    fn volume(fs_type: &str, targets: &[&str]) -> Volume {
        Volume {
            uuid: "3f1c".into(),
            fs_type: fs_type.into(),
            encrypted: false,
            size_bytes: 0,
            used_bytes: 0,
            avail_bytes: 0,
            mounts: targets
                .iter()
                .map(|t| crate::domain::VolumeMount {
                    target: (*t).into(),
                    fsroot: "/".into(),
                    subvolume: None,
                    options: vec!["rw".into()],
                })
                .collect(),
            contains_home: false,
        }
    }

    /// The mount points of a machine with `/`, `/home`, `/data` and
    /// `/data/sub` each mounted from its own filesystem.
    fn mount_points() -> Vec<String> {
        ["/", "/home", "/data", "/data/sub"]
            .map(String::from)
            .to_vec()
    }

    /// The view of `listing` placed as against `volume` and [`mount_points`].
    fn placed_view(listing: &SnapshotListing, volume: &Volume) -> SnapshotsView {
        let points = mount_points();
        let placements = config_placements(listing, volume, Some(&points));
        snapshots_view(listing, None, &placements)
    }

    /// Every snapshot but 0 of `category`, which has its own reason.
    fn not_live(category: &CategoryResult) -> Vec<&ScanItem> {
        let live = |i: &&ScanItem| i.item.snapshot.as_ref().is_some_and(|m| m.number == 0);
        category.items.iter().filter(|i| !live(i)).collect()
    }

    #[test]
    fn a_config_resolves_to_the_deepest_mount_that_holds_its_subvolume() {
        let config = |name: &str, subvolume: Option<&str>| ConfigListing {
            subvolume: subvolume.map(String::from),
            ..listed(name, ROOT_CSV)
        };
        let listing = snapper(
            vec![
                config("root", Some("/")),
                config("home", Some("/home")),
                config("data", Some("/data")),
                config("sub", Some("/data/sub/deep")),
                config("homes", Some("/homes")),
                config("none", None),
            ],
            known(&[], None),
        );
        let points = mount_points();
        let on_root = config_placements(&listing, &volume("btrfs", &["/"]), Some(&points));
        assert_eq!(
            on_root,
            BTreeMap::from([
                ("data".into(), ConfigPlacement::OtherVolume),
                ("home".into(), ConfigPlacement::OtherVolume),
                ("homes".into(), ConfigPlacement::OnVolume),
                ("none".into(), ConfigPlacement::Unknown),
                ("root".into(), ConfigPlacement::OnVolume),
                ("sub".into(), ConfigPlacement::OtherVolume),
            ])
        );
        let on_data = config_placements(&listing, &volume("btrfs", &["/data/sub"]), Some(&points));
        assert_eq!(on_data["sub"], ConfigPlacement::OnVolume);
        assert_eq!(on_data["data"], ConfigPlacement::OtherVolume);
        assert_eq!(on_data["root"], ConfigPlacement::OtherVolume);

        let unread = config_placements(&listing, &volume("btrfs", &["/"]), None);
        assert!(
            unread.values().all(|p| *p == ConfigPlacement::Unknown),
            "{unread:?}"
        );
        let ext4 = config_placements(&listing, &volume("ext4", &["/"]), Some(&points));
        assert!(
            ext4.values().all(|p| *p == ConfigPlacement::NotBtrfs),
            "{ext4:?}"
        );
    }

    #[test]
    fn a_document_without_a_subvolume_lists_every_snapshot_as_of_an_unknown_volume() {
        let listing: SnapshotListing = serde_json::from_value(json!({
            "source": "snapper",
            "configs": [{"config": "root", "listing": {"state": "listed", "output": ROOT_CSV}}],
            "protected": {"state": "known", "running": [], "default": null},
        }))
        .unwrap();
        let (category, _, _) = parts(placed_view(&listing, &volume("btrfs", &["/"])));
        assert_eq!(category.items.len(), 4);
        for i in not_live(&category) {
            assert_eq!(
                i.item.unavailable,
                Some("Leteo can't tell which Volume this config is on."),
                "{:?}",
                i.item.path
            );
        }
    }

    #[test]
    fn snapshots_of_a_config_on_another_volume_are_listed_but_refused() {
        let listing = snapper(
            vec![listed("home", HOME_CSV), listed("root", ROOT_CSV)],
            known(&[], None),
        );
        let (category, _, _) = parts(placed_view(&listing, &volume("btrfs", &["/"])));
        let s412 = item(&category, "home", 412);
        assert!(!s412.preselected);
        assert_eq!(
            s412.item.unavailable,
            Some("Its config's subvolume is on another Volume; scan that Volume to delete it.")
        );
        assert_eq!(item(&category, "root", 412).item.unavailable, None);
        assert_eq!(item(&category, "root", 413).item.unavailable, None);

        let scan = crate::domain::ScanResult::new(
            PathBuf::from("/home/u"),
            vec![PathBuf::from("/"), PathBuf::from("/home")],
            category.items.iter().map(|i| i.item.clone()).collect(),
        );
        let id = |config: &str, number: u32| {
            let path = PathBuf::from(format!("snapper:{config}/{number}"));
            scan.items()
                .find(|(_, i)| i.path == path)
                .map(|(id, _)| id)
                .unwrap()
        };
        assert_eq!(
            crate::domain::Plan::from_selection(&scan, &[id("root", 412), id("home", 412)], &[]),
            Err(crate::domain::PlanError::Unavailable {
                item: id("home", 412)
            })
        );
        let plan =
            crate::domain::Plan::from_selection(&scan, &[id("root", 412), id("root", 413)], &[])
                .unwrap();
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        assert_eq!(
            step.kind(),
            &crate::domain::StepKind::Privileged {
                op: PrivilegedOp::SnapperDelete {
                    config: "root".into(),
                    ids: vec![412, 413],
                },
            }
        );
    }

    #[test]
    fn a_scanned_volume_that_is_not_btrfs_has_no_selectable_snapshot() {
        let listing = snapper(
            vec![listed("home", HOME_CSV), listed("root", ROOT_CSV)],
            known(&[], None),
        );
        let (category, _, _) = parts(placed_view(&listing, &volume("ext4", &["/", "/home"])));
        assert_eq!(category.items.len(), 6);
        for i in not_live(&category) {
            assert_eq!(
                i.item.unavailable,
                Some("The scanned Volume is not btrfs; scan the Volume this snapshot is on to delete it."),
                "{:?}",
                i.item.path
            );
        }
    }

    #[test]
    fn a_protected_reason_comes_before_the_placement() {
        let listing = snapper(vec![listed("root", ROOT_CSV)], known(&[1], None));
        let (category, _, _) = parts(placed_view(&listing, &volume("ext4", &["/"])));
        assert_eq!(
            item(&category, "root", 0).item.unavailable,
            Some(LIVE_FILESYSTEM)
        );
        assert_eq!(item(&category, "root", 1).item.unavailable, Some(RUNNING));
    }
}
