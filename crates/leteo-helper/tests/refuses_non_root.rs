//! Spawns the real `leteo-helper` binary the way an unprivileged user could,
//! without pkexec, and checks that it refuses before doing anything.
//!
//! It is never given `PKEXEC_UID` or a valid op: `PKEXEC_UID` is removed and
//! stdin is `not json`. Even a helper whose privilege check has regressed, or a
//! suite run as root, then stops at `NoCaller` or `BadInput`, before any op is
//! built or run.

use std::fs;
use std::io::{ErrorKind, Write};
use std::process::{Command, Stdio};

use leteo_helper::exit::Exit;
use leteo_helper::system::effective_uid;

#[test]
fn refuses_to_run_without_pkexec_as_a_normal_user() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_leteo-helper"))
        .env_remove("PKEXEC_UID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // The helper refuses before it reads stdin, and may already have exited,
    // so a closed pipe is the documented contract, not a failure.
    let mut stdin = child.stdin.take().unwrap();
    if let Err(e) = stdin.write_all(b"not json") {
        assert_eq!(e.kind(), ErrorKind::BrokenPipe, "writing stdin: {e}");
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();

    let euid = effective_uid(&fs::read_to_string("/proc/self/status").unwrap()).unwrap();
    let expected = if euid == 0 {
        Exit::NoCaller
    } else {
        Exit::NotRoot
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(i32::from(expected.code())),
        "euid {euid}: expected {expected:?}; stderr: {stderr}"
    );
    assert!(
        output.stdout.is_empty(),
        "the helper wrote to stdout: {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(!stderr.is_empty(), "the helper refused without saying why");
}
