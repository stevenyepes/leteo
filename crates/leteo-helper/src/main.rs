//! The `leteo-helper` binary, run as root by pkexec. All of its behaviour is
//! in [`leteo_helper::run`]: this only hands it the process's real arguments,
//! stdin, stdout, stderr, system, runner and audit log, and exits with the code
//! of the `Exit` it returns.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io;
use std::process::ExitCode;

use leteo_helper::audit::AuditLocation;
use leteo_helper::runner::OpRunner;
use leteo_helper::system::RealSystem;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let exit = leteo_helper::run(
        &args,
        &mut io::stdin().lock(),
        &mut io::stdout(),
        &mut io::stderr(),
        &RealSystem,
        &mut OpRunner,
        &AuditLocation::production(),
    );
    ExitCode::from(exit.code())
}
