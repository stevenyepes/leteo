//! Adapters that touch the outside world: they run processes, read the
//! environment or keep files on disk, and hand what they got to `leteo_core`.
//!
//! Pure adapters (parsers, formatters) live in `leteo_core::adapters`, never
//! here (D5). An adapter in this module runs a tool with a fixed argv and
//! passes its text on unparsed.
//!
//! - [`df`]: runs `df` on each touched mount point to read the bytes
//!   available there.
//! - [`process`]: runs one tool with a deadline and a cancel flag, no shell.
//! - [`run`]: rebuilds the Plan of the selected Items from the stored Scan,
//!   preflights its Steps and runs them.
//! - [`scan`]: walks a Volume and gathers the evidence `leteo_core` classifies.
//! - [`scan_cache`]: keeps the last completed Scan of each Volume on disk,
//!   written atomically.
//! - [`snapper`]: lists snapper's configs directory to tell whether it is set up.
//! - [`volumes`]: runs `findmnt` and `lsblk` to detect the machine's Volumes.

pub mod df;
pub mod process;
pub mod run;
pub mod scan;
pub mod scan_cache;
pub mod snapper;
pub mod volumes;
