//! Lists the machine's snapshots through the query Gate and puts snapper's
//! into the last Scan as the Snapshots Category.
//!
//! One listing launches [`PKEXEC`](leteo_core::domain::PKEXEC) at most
//! twice, with no retry, the ops of [`LISTING_OPS`] in order:
//! [`PrivilegedOp::SnapshotList`], then, for a snapper listing,
//! [`PrivilegedOp::QgroupShow`] for the sizes. [`listing_gate`] shows the
//! same launch and ops on the Gate card before it is answered. The helper
//! writes each document whole on stdout; it is parsed here and
//! [`snapshots_view`] builds what the Snapshots screen shows.
//!
//! Only a snapshot on the listing's Volume may be selected: each snapper
//! config's `SUBVOLUME` is placed against that Volume through the live mount
//! table, as [`config_placements`] decides, so the Run measures what it
//! frees on the filesystem the snapshot is on.
//!
//! The listing's Volume is the one the webview shows. When a Scan of it ran
//! this session, the snapshots go into that Scan. Otherwise, such as right
//! after launch with only a cached report on screen, the Volume is read
//! fresh, as `list_volumes` reads it, and a snapper listing is stored as a
//! stand-in Scan holding the snapshots alone ([`LastScan::for_listing`]):
//! they were listed just now, so they may enter a Plan, and no cached Item
//! does (D128).

use std::collections::BTreeMap;
use std::io;

use leteo_core::adapters::mountinfo;
use leteo_core::domain::{
    config_placements, snapshots_view, GateSkipReason, ListingGate, PrivilegedOp, QgroupReading,
    SnapshotListing, SnapshotsOutcome, SnapshotsView, Volume, SNAPSHOTS_CATEGORY_ID,
};

use super::run::{
    capture_gate, gate_command, helper_installed, read_mountinfo, Captured, RunError, RunSession,
};
use super::scan::{self, LastScan, ScanSession};
use super::volumes;

/// The ops one listing launches, in the order it launches them; the second
/// only for a snapper listing.
const LISTING_OPS: [PrivilegedOp; 2] = [PrivilegedOp::SnapshotList, PrivilegedOp::QgroupShow];

/// What the List snapshots Gate runs as root: [`gate_command`]'s program
/// then its args, and every op of [`LISTING_OPS`], in the order
/// [`list_snapshots`] launches them.
pub fn listing_gate() -> ListingGate {
    let command = gate_command();
    let launch = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    ListingGate {
        launch,
        ops: LISTING_OPS.to_vec(),
    }
}

/// Lists the snapshots of the Volume whose UUID is `volume_id` through
/// [`gate_command`] and, for snapper, puts the Snapshots Category into the
/// Scan of it stored in `scans`, or stores a stand-in for it; see
/// [`list_snapshots_for`]. The Volumes are read fresh through
/// [`volumes::detect`] only when no Scan of it is stored.
///
/// # Errors
///
/// Those of [`list_snapshots_for`].
pub fn list_snapshots(
    runs: &RunSession,
    scans: &ScanSession,
    volume_id: &str,
) -> Result<SnapshotsOutcome, String> {
    list_snapshots_for(
        runs,
        scans,
        volume_id,
        &mut || volumes::detect().map_err(|e| e.to_string()),
        &mut helper_installed,
        &mut read_mountinfo,
        &mut |op| capture_gate(op, gate_command()),
    )
}

/// Where a listing's snapper Category goes.
enum Target {
    /// Into the Scan stored in the session, which is of the listing's Volume.
    Stored(Volume),
    /// Into a [`LastScan::for_listing`] stand-in for this freshly read
    /// Volume, stored only once snapper has listed.
    Fresh(Volume),
}

/// [`list_into`] for the Volume whose UUID is `volume_id`, the Volume the
/// webview shows. When the Scan stored in `scans` is of it, the listing goes
/// into that Scan. Otherwise the Volume is read fresh through
/// `detect_volumes`, after the busy slots are taken and before anything
/// launches, and never from a cached report: the stored Scan, of another
/// Volume or of none, is left as it is until snapper lists, and is then
/// replaced by a [`LastScan::for_listing`] stand-in holding the listed
/// snapshots alone. A listing that is skipped, fails or is btrfs stores
/// nothing.
///
/// # Errors
///
/// Those of [`list_into`]; and, when no Scan of the Volume is stored,
/// `detect_volumes` failing or finding no Volume with `volume_id`, both
/// before anything launches.
pub(crate) fn list_snapshots_for(
    runs: &RunSession,
    scans: &ScanSession,
    volume_id: &str,
    detect_volumes: &mut dyn FnMut() -> Result<Vec<Volume>, String>,
    helper_installed: &mut dyn FnMut() -> bool,
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    launch: &mut dyn FnMut(&PrivilegedOp) -> Result<Captured, String>,
) -> Result<SnapshotsOutcome, String> {
    list_into(
        runs,
        scans,
        &mut |scans| {
            let stored = scans
                .read_last(|last| last.volume.clone())
                .filter(|volume| volume.uuid == volume_id);
            if let Some(volume) = stored {
                return Ok(Target::Stored(volume));
            }
            detect_volumes()?
                .into_iter()
                .find(|volume| volume.uuid == volume_id)
                .map(Target::Fresh)
                .ok_or_else(|| {
                    format!("no Volume {volume_id} is mounted, so its snapshots cannot be listed")
                })
        },
        helper_installed,
        read_mountinfo,
        launch,
    )
}

/// [`list_into`] the Scan stored in `scans` alone, which must exist.
///
/// # Errors
///
/// Those of [`list_into`], and no Scan is stored, before anything launches.
#[cfg(test)]
pub(crate) fn list_snapshots_with(
    runs: &RunSession,
    scans: &ScanSession,
    helper_installed: &mut dyn FnMut() -> bool,
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    launch: &mut dyn FnMut(&PrivilegedOp) -> Result<Captured, String>,
) -> Result<SnapshotsOutcome, String> {
    list_into(
        runs,
        scans,
        &mut |scans| {
            scans
                .read_last(|last| Target::Stored(last.volume.clone()))
                .ok_or_else(|| "no Scan has run yet, so snapshots cannot be listed".to_owned())
        },
        helper_installed,
        read_mountinfo,
        launch,
    )
}

/// The listing behind [`list_snapshots`], once `target` has said where its
/// snapper Category goes, reading whether the helper is installed through
/// `helper_installed`, the live mount table through `read_mountinfo` and
/// running each query through `launch`.
///
/// It holds the busy slots of `runs` and `scans` from start to end, through
/// [`RunSession::begin_listing`], so no Run, Scan or other listing overlaps
/// it; they are freed on every return. With the helper missing nothing is
/// launched (D187). Otherwise `launch` runs [`LISTING_OPS`] in order: first
/// [`PrivilegedOp::SnapshotList`]; 126 or 127 skips the listing. A snapper
/// listing then runs [`PrivilegedOp::QgroupShow`] once: when that is skipped, fails or does
/// not parse, the listing still succeeds with its quotas unread. The view
/// of a snapper listing has its Category upserted into the stored Scan, or
/// stored as a [`LastScan::for_listing`] stand-in for a [`Target::Fresh`]
/// Volume; a btrfs listing inserts nothing. For a [`Target::Stored`] Scan an
/// earlier listing's Category is removed before the first launch, so a
/// listing that is skipped, fails or is btrfs leaves the stored Scan with
/// none.
///
/// A snapper listing's configs are placed against the target's Volume
/// with the mount points `read_mountinfo` gives, read once after the
/// launches; a snapshot not on that Volume is upserted unavailable. When the
/// table cannot be read or parsed, no config's Volume is known.
///
/// # Errors
///
/// A Run, Scan or other listing holds a busy slot, `target` errs, the
/// first launch fails (any exit but 0, 126 and 127, or a document over the
/// cap), or its document does not parse.
fn list_into(
    runs: &RunSession,
    scans: &ScanSession,
    target: &mut dyn FnMut(&ScanSession) -> Result<Target, String>,
    helper_installed: &mut dyn FnMut() -> bool,
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    launch: &mut dyn FnMut(&PrivilegedOp) -> Result<Captured, String>,
) -> Result<SnapshotsOutcome, String> {
    let _held = runs.begin_listing(scans).map_err(|e| match e {
        RunError::ScanRunning => "a Scan is running, so snapshots cannot be listed".to_owned(),
        RunError::Listing => e.to_string(),
        _ => "a Run is running, so snapshots cannot be listed".to_owned(),
    })?;
    let target = target(scans)?;
    let volume = match &target {
        Target::Stored(volume) => {
            // The earlier listing's snapshots go first: only this one, if
            // snapper lists it, puts them back.
            scans
                .remove_category(SNAPSHOTS_CATEGORY_ID)
                .map_err(|e| e.to_string())?;
            volume.clone()
        }
        Target::Fresh(volume) => volume.clone(),
    };
    if !helper_installed() {
        return Ok(SnapshotsOutcome::Skipped {
            reason: GateSkipReason::HelperMissing,
        });
    }
    let [list_op, qgroup_op] = &LISTING_OPS;
    let document = match launch(list_op)? {
        Captured::Document(document) => document,
        Captured::Skipped(reason) => return Ok(SnapshotsOutcome::Skipped { reason }),
    };
    let listing: SnapshotListing = serde_json::from_str(&document)
        .map_err(|e| format!("the snapshot listing did not parse: {e}"))?;
    let qgroups = match listing {
        SnapshotListing::Snapper { .. } => match launch(qgroup_op) {
            Ok(Captured::Document(document)) => {
                serde_json::from_str::<QgroupReading>(&document).ok()
            }
            Ok(Captured::Skipped(_)) | Err(_) => None,
        },
        SnapshotListing::Btrfs { .. } => None,
    };
    let placements = match listing {
        SnapshotListing::Snapper { .. } => {
            let points = read_mountinfo()
                .ok()
                .and_then(|text| mountinfo::mount_points(&text).ok());
            config_placements(&listing, &volume, points.as_deref())
        }
        SnapshotListing::Btrfs { .. } => BTreeMap::new(),
    };
    let view = snapshots_view(&listing, qgroups.as_ref(), &placements);
    if let SnapshotsView::Snapper { category, .. } = &view {
        match target {
            Target::Stored(_) => scans
                .upsert_category(category.clone())
                .map_err(|e| e.to_string())?,
            Target::Fresh(volume) => scans.store(LastScan::for_listing(
                volume,
                scan::home(),
                category.clone(),
                scan::unix_now(),
            )),
        }
    }
    Ok(SnapshotsOutcome::Listed { view })
}
