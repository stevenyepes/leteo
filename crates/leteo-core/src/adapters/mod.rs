//! Adapters that are pure: parsers and formatters that turn values into
//! other values, with no filesystem, process or network access.
//!
//! Adapters that touch the outside world implement a trait from
//! [`crate::ports`] and live in `src-tauri/src/adapters/` or in a later
//! crate, never here. None exist yet.
