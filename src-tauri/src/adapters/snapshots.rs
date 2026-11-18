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
//! Only a snapshot on the last scanned Volume may be selected: each snapper
//! config's `SUBVOLUME` is placed against that Volume through the live mount
//! table, as [`config_placements`] decides, so the Run measures what it
//! frees on the filesystem the snapshot is on.

use std::collections::BTreeMap;
use std::io;

use leteo_core::adapters::mountinfo;
use leteo_core::domain::{
    config_placements, snapshots_view, GateSkipReason, ListingGate, PrivilegedOp, QgroupReading,
    SnapshotListing, SnapshotsOutcome, SnapshotsView, SNAPSHOTS_CATEGORY_ID,
};

use super::run::{
    capture_gate, gate_command, helper_installed, read_mountinfo, Captured, RunError, RunSession,
};
use super::scan::ScanSession;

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

/// Lists the snapshots through [`gate_command`] and, for snapper, upserts
/// the Snapshots Category into the last Scan stored in `scans`; see
/// [`list_snapshots_with`].
///
/// # Errors
///
/// Those of [`list_snapshots_with`].
pub fn list_snapshots(runs: &RunSession, scans: &ScanSession) -> Result<SnapshotsOutcome, String> {
    list_snapshots_with(
        runs,
        scans,
        &mut helper_installed,
        &mut read_mountinfo,
        &mut |op| capture_gate(op, gate_command()),
    )
}

/// [`list_snapshots`], reading whether the helper is installed through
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
/// of a snapper listing has its Category upserted into the stored Scan; a
/// btrfs listing inserts nothing. An earlier listing's Category is removed
/// before the first launch, so a listing that is skipped, fails or is btrfs
/// leaves the stored Scan with none.
///
/// A snapper listing's configs are placed against the stored Scan's Volume
/// with the mount points `read_mountinfo` gives, read once after the
/// launches; a snapshot not on that Volume is upserted unavailable. When the
/// table cannot be read or parsed, no config's Volume is known.
///
/// # Errors
///
/// A Run, Scan or other listing holds a busy slot, no Scan is stored, the
/// first launch fails (any exit but 0, 126 and 127, or a document over the
/// cap), or its document does not parse.
pub(crate) fn list_snapshots_with(
    runs: &RunSession,
    scans: &ScanSession,
    helper_installed: &mut dyn FnMut() -> bool,
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    launch: &mut dyn FnMut(&PrivilegedOp) -> Result<Captured, String>,
) -> Result<SnapshotsOutcome, String> {
    let _held = runs.begin_listing(scans).map_err(|e| match e {
        RunError::ScanRunning => "a Scan is running, so snapshots cannot be listed".to_owned(),
        RunError::Listing => e.to_string(),
        _ => "a Run is running, so snapshots cannot be listed".to_owned(),
    })?;
    let Some(volume) = scans.read_last(|last| last.volume.clone()) else {
        return Err("no Scan has run yet, so snapshots cannot be listed".to_owned());
    };
    // The earlier listing's snapshots go first: only this one, if snapper
    // lists it, puts them back.
    scans
        .remove_category(SNAPSHOTS_CATEGORY_ID)
        .map_err(|e| e.to_string())?;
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
        scans
            .upsert_category(category.clone())
            .map_err(|e| e.to_string())?;
    }
    Ok(SnapshotsOutcome::Listed { view })
}
