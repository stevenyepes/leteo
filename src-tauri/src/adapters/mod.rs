//! Adapters that touch the outside world: they run processes or read the
//! environment and hand what they got to `leteo_core`.
//!
//! Pure adapters (parsers, formatters) live in `leteo_core::adapters`, never
//! here (D5). An adapter in this module runs a tool with a fixed argv and
//! passes its text on unparsed.
//!
//! - [`volumes`]: runs `findmnt` and `lsblk` to detect the machine's Volumes.

pub mod volumes;
