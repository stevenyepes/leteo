//! Leteo's pure domain core.
//!
//! The invariant for everything in this crate: synchronous code only, with no
//! `async fn` and no filesystem, process or network access. Anything
//! that touches the outside world lives behind a trait in [`ports`] and is
//! implemented outside this crate, so the domain stays testable with plain
//! unit tests.
//!
//! - [`domain`]: value types and rules of the problem itself.
//! - [`detectors`]: the rules that turn what a Scan saw into Items.
//! - [`ports`]: synchronous traits the domain needs from the outside world.
//! - [`adapters`]: pure adapters only (parsers, formatters).

#![warn(missing_docs)]

pub mod adapters;
pub mod detectors;
pub mod domain;
pub mod ports;
