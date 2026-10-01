//! Ports: the synchronous traits the domain needs from the outside world.
//!
//! Each port is a trait defined here and implemented by an adapter outside
//! the core, so domain code can be exercised with in-memory fakes. None exist
//! yet; add one only when a domain rule needs it.
