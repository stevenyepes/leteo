//! Domain types: plain data and the rules that apply to it.

mod app_info;
mod category;
mod clean_method;
mod evidence;
mod item;
mod preselect;
mod privileged_op;
mod safety;
mod scan;
mod settings;
mod staleness;
mod volume;

pub use app_info::AppInfo;
pub use category::Category;
pub(crate) use clean_method::is_unsafe_display_char;
pub use clean_method::CleanMethod;
pub use evidence::{DirEvidence, Entry, EntryKind, HostContext, ProjectContext, MAX_READ_BYTES};
pub use item::{Item, RecurrenceTip};
pub use preselect::preselected;
pub use privileged_op::{OpError, PrivilegedOp, MIN_JOURNAL_SIZE_BYTES};
pub use safety::Safety;
pub use scan::{
    CategoryResult, DeniedPath, DeniedReason, ProbeReading, ProgressThrottle, RescanOutcome,
    ScanItem, ScanOutcome, ScanProgress, ScanReport,
};
pub use settings::{matches_root, Settings};
pub use staleness::Staleness;
pub use volume::{is_pseudo_fs, mark_home, walk_mounts, Volume, VolumeMount};
