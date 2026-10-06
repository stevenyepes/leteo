//! Adapters that are pure: parsers and formatters that turn values into
//! other values, with no filesystem, process or network access.
//!
//! - [`pairs`]: the tokenizer for util-linux `-P` output.
//! - [`findmnt`]: the parser for `findmnt -P -b` output into mount rows.
//! - [`lsblk`]: the parser for `lsblk -P -b -s` output into block rows, and
//!   the walk that tells whether a source device sits on LUKS.
//! - [`volumes`]: the assembler that groups findmnt and lsblk rows into
//!   Volumes.
//!
//! Adapters that touch the outside world implement a trait from
//! [`crate::ports`] and live in `src-tauri/src/adapters/` or in a later
//! crate, never here (D5). They run the tool and hand its text to the
//! parsers in this module.

pub mod findmnt;
pub mod lsblk;
pub mod pairs;
pub mod volumes;
