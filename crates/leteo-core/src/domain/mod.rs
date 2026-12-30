//! Domain types: plain data and the rules that apply to it.

mod app_info;
mod audit;
mod category;
mod clean_method;
mod evidence;
mod fingerprint;
mod gap;
mod gate;
mod history;
mod item;
mod move_target;
mod owner;
mod pins;
mod plan;
mod preselect;
mod privileged_op;
mod project_group;
mod reconciliation;
mod remembered;
mod run;
mod safety;
mod scan;
mod scan_result;
mod settings;
mod snapshot_query;
mod snapshots;
mod staleness;
mod toolchain;
mod uninstall;
mod volume;

pub use app_info::AppInfo;
pub use audit::{AuditEntry, AuditResult};
pub use category::Category;
pub(crate) use clean_method::{cargo_build_dir_config, display_argv, is_unsafe_display_char};
pub use clean_method::{CleanMethod, SteamAction, STEAM_MOVE_URL};
pub use evidence::{
    DirEvidence, Entry, EntryKind, HostContext, ProjectContext, CCACHE_DIR, COMPOSER_CACHE,
    GEM_USER_DIR, GO_BUILD_CACHE, GO_MOD_CACHE, HF_HUB, MAX_READ_BYTES, NUGET_PACKAGES, PIP_CACHE,
    PNPM_STORE, POETRY_CACHE, PUB_CACHE, UV_CACHE, YARN_CACHE,
};
pub use fingerprint::{Fingerprint, ParseFingerprintError};
pub use gap::{
    attribute_gap, deleted_target, held_open, snapshotted_bytes, GapCause, GapCauseKind,
    GapEvidence, HeldOpen, OpenFd, OpenFdScan, OpenFiles,
};
pub use gate::{
    gate_launch, gate_outcome, GateDecision, GateSkipReason, AUDIT_LOG, AUDIT_LOG_ROTATED, HELPER,
    PKEXEC, PKEXEC_ARGS, POLKIT_ACTION, POLKIT_POLICY,
};
pub use history::{PlannedStep, RunMount, RunRecord, RunVolume, RUN_HISTORY_SCHEMA_VERSION};
pub use item::{AgentWorktree, Item, RecurrenceTip, SnapshotMeta, SteamGame};
pub use move_target::{
    fits, move_targets, too_large_for_fs, MoveFit, MoveTarget, MOVE_HEADROOM_BYTES,
    VFAT_MAX_FILE_BYTES,
};
pub use owner::{stale_worktree, Owner, OwnerKind, WorktreeActivity};
pub use pins::{canonical_tool, Pin, PinIndex, PinStatus};
pub use plan::{
    unsafe_remove_path, MovePath, MoveRequest, Plan, PlanError, ScanContextError, Step, StepId,
    StepKind, UnsafePath,
};
pub use preselect::preselected;
pub use privileged_op::{is_valid_config_name, OpError, PrivilegedOp, MIN_JOURNAL_SIZE_BYTES};
pub use project_group::ProjectGroup;
pub use reconciliation::{
    commit_interval_secs, compresses, may_be_compressed, moved_bytes, reconcile,
    settle_deadline_secs, settle_window, settled, touched_mounts, DfReading, Reconciliation,
    SettleReading, SettleWindow, DEFAULT_COMMIT_SECS, SETTLE_MARGIN_SECS, SETTLE_POLL_SECS,
};
pub use remembered::{
    is_choice_key, prune_choices, RememberedChoice, RememberedChoices, MAX_CHOICE_KEY_LEN,
    MAX_REMEMBERED_CHOICES, REMEMBERED_CHOICES_SCHEMA_VERSION, REMEMBERED_CHOICE_MAX_AGE_SECS,
};
pub use run::{
    blocking_dependency, protected_reason, MoveStage, NotRunReason, OutputStream, PreflightResult,
    Protected, RunEvent, RunReport, StepOutcome, StepPreflight, StepResult, FLOOR_DIRS,
};
pub use safety::Safety;
pub use scan::{
    remove_category, upsert_category, CategoryResult, DeniedPath, DeniedReason, FoundSoFar,
    ProbeReading, ProgressThrottle, RescanOutcome, ScanItem, ScanOutcome, ScanProgress, ScanReport,
    SCAN_CACHE_SCHEMA_VERSION,
};
pub use scan_result::{ItemId, ScanResult, SelectionError};
pub use settings::{
    is_excluded, is_protected, matches_root, protecting_entry, AgentRootError, DetectorIdError,
    ExcludedPathError, ProtectedPathError, Settings, ThresholdError, VolumeIdError,
};
pub use snapshot_query::{
    btrfs_mounts_argv, btrfs_snapshot_list_argv, qgroup_show_argv, snapper_list_argv,
    ConfigListing, FilesystemListing, FilesystemQgroups, Listing, ProtectedSnapshots,
    QgroupReading, QuotaCapture, Quotas, SnapshotListing, SNAPPER_LIST_COLUMNS,
};
pub use snapshots::{
    config_placements, is_snapshot_identifier, snapshots_view, ConfigPlacement, FailedTarget,
    ListingGate, QuotaState, RawFilesystem, RawListing, RawSubvolume, SnapperConfig,
    SnapshotsOutcome, SnapshotsView, SNAPSHOTS_CATEGORY_ID,
};
pub use staleness::Staleness;
pub use toolchain::{Toolchain, ToolchainDefaults, ToolchainManager, UNPINNED_TOOLTIP};
pub(crate) use uninstall::{uninstalls_exactly, TOOLCHAIN_MANAGERS};
pub use volume::{is_pseudo_fs, mark_home, walk_mounts, Volume, VolumeMount};
