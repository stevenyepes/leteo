//! Runs one `Signature::Probe` detector's command and parses what it prints.

use std::ffi::OsStr;
use std::fmt;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use leteo_core::detectors::ProbeReading;

use crate::adapters::process::{self, ToolError};

/// Why a probe gave no readings.
#[derive(Debug)]
pub(super) enum ProbeError {
    /// Its argv is empty.
    NoProgram,
    /// Its program is not an absolute path, so it was never run.
    NotAbsolute(&'static str),
    /// Its program ran and failed, or was cancelled.
    Tool(ToolError),
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoProgram => f.write_str("the probe names no program"),
            Self::NotAbsolute(program) => {
                write!(f, "the probe program {program} is not an absolute path")
            }
            Self::Tool(e) => e.fmt(f),
        }
    }
}

/// Runs `argv` directly, never through a shell, for at most `timeout` or
/// until `cancel` is seen set, and parses its stdout with `parse`.
///
/// `argv[0]` must be absolute: a bare name would be looked up on `PATH`, so
/// it is an error and nothing is spawned.
pub(super) fn run(
    argv: &'static [&'static str],
    parse: fn(&str) -> Vec<ProbeReading>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<Vec<ProbeReading>, ProbeError> {
    let (&program, args) = argv.split_first().ok_or(ProbeError::NoProgram)?;
    let path = Path::new(program);
    if !path.is_absolute() {
        return Err(ProbeError::NotAbsolute(program));
    }
    let tool = path.file_name().and_then(OsStr::to_str).unwrap_or(program);
    let stdout =
        process::run(tool, program, args, timeout, Some(cancel)).map_err(ProbeError::Tool)?;
    Ok(parse(&stdout))
}
