//! Reads the files running processes hold open after they were deleted, so
//! the Reconciliation can name what a process still pins.
//!
//! Read-only and as the user: each `/proc/<pid>/fd/<n>` link is read, and
//! only one whose text ends ` (deleted)` is stat'ed through the link, which
//! reaches the file itself. Nothing is opened, signalled or closed. A process
//! whose `fd` cannot be read, another user's or root's, is counted, never
//! guessed at; a kernel thread, which holds no files, is not counted. Which of
//! the fds are files the Run deleted is decided in `leteo_core`
//! ([`leteo_core::domain::held_open`]).

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

use leteo_core::domain::{deleted_target, OpenFd, OpenFdScan};

use super::preflight::comm;

/// How long one read of `/proc` may take before the processes left are
/// counted as not inspected.
pub const OPEN_FILES_BUDGET: Duration = Duration::from_secs(2);

/// The deleted files held open in `/proc` now, by every process but
/// `own_pid`, within [`OPEN_FILES_BUDGET`].
pub fn read(own_pid: u32) -> OpenFdScan {
    read_from(
        Path::new("/proc"),
        own_pid,
        Instant::now() + OPEN_FILES_BUDGET,
    )
}

/// The deleted files held open in the `/proc` at `proc`, by every process
/// but `own_pid`, read until `deadline`.
///
/// An entry that is no pid, `own_pid`, or a process gone since `proc` was
/// listed is passed over. A process whose `fd` cannot be read for any other
/// reason, or that `deadline` leaves unread, adds one to
/// [`OpenFdScan::uninspected`], unless its `cmdline` reads empty: a kernel
/// thread, which holds no files. An fd whose link is not a
/// [`deleted_target`], is not UTF-8, or cannot be stat'ed is passed over.
/// An unreadable `proc` gives an empty scan.
pub fn read_from(proc: &Path, own_pid: u32, deadline: Instant) -> OpenFdScan {
    let mut scan = OpenFdScan::default();
    for entry in fs::read_dir(proc).into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == own_pid {
            continue;
        }
        let dir = entry.path();
        let fds = if Instant::now() >= deadline {
            Err(ErrorKind::TimedOut)
        } else {
            fs::read_dir(dir.join("fd")).map_err(|e| e.kind())
        };
        let fds = match fds {
            Ok(fds) => fds,
            Err(ErrorKind::NotFound) => continue,
            Err(_) => {
                if holds_files(&dir) {
                    scan.uninspected = scan.uninspected.saturating_add(1);
                }
                continue;
            }
        };
        let mut process: Option<String> = None;
        for fd in fds.flatten() {
            let path = fd.path();
            let Ok(link) = fs::read_link(&path) else {
                continue;
            };
            let Some(link) = link.to_str().filter(|link| deleted_target(link).is_some()) else {
                continue;
            };
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            scan.fds.push(OpenFd {
                pid,
                process: process.get_or_insert_with(|| comm(&dir)).clone(),
                link: link.to_owned(),
                dev: meta.dev(),
                ino: meta.ino(),
                links: meta.nlink(),
                bytes: meta.blocks().saturating_mul(512),
            });
        }
    }
    scan
}

/// Whether the process at `dir` may hold files: its `cmdline` is not empty.
/// A kernel thread's is, and so is a zombie's; one gone since reads as none.
/// A `cmdline` that cannot be read is taken to hold files, so it is counted.
fn holds_files(dir: &Path) -> bool {
    match fs::read(dir.join("cmdline")) {
        Ok(cmdline) => !cmdline.is_empty(),
        Err(e) => e.kind() != ErrorKind::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use leteo_core::domain::held_open;

    use super::*;

    /// A new, empty directory under the temp dir. Never deleted, as in the
    /// Run tests.
    fn fixture() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("leteo-open-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn later() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    /// A fake `/proc/<pid>` under `proc` with `cmdline`.
    fn process(proc: &Path, pid: u32, cmdline: &[u8]) -> PathBuf {
        let dir = proc.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("cmdline"), cmdline).unwrap();
        fs::write(dir.join("comm"), "fake\n").unwrap();
        dir
    }

    /// The real `/proc` sees a file this test deleted while holding it
    /// open, with its allocated bytes, and core counts it as the Run's.
    #[test]
    fn a_deleted_file_this_process_holds_is_found_in_the_real_proc() {
        let dir = fixture();
        let path = dir.join("held.bin");
        let mut file = fs::File::create(&path).unwrap();
        file.write_all(&[7u8; 64 * 1024]).unwrap();
        file.sync_all().unwrap();
        fs::remove_file(&path).unwrap();

        // Own pid 0 is no process, so this one is read too.
        let scan = read_from(Path::new("/proc"), 0, later());
        let own = std::process::id();
        let held = held_open(&scan, &[dir.as_path()]);

        assert!(
            scan.fds.iter().any(|fd| fd.pid == own && fd.links == 0),
            "{:?}",
            scan.fds
        );
        assert_eq!(held.processes.len(), 1, "{held:?}");
        assert_eq!(held.processes[0].pid, own);
        assert!(held.held_bytes >= 64 * 1024, "{held:?}");
        drop(file);
    }

    #[test]
    fn own_pid_is_never_read() {
        let dir = fixture();
        let path = dir.join("held.bin");
        let file = fs::File::create(&path).unwrap();
        fs::remove_file(&path).unwrap();

        let scan = read_from(Path::new("/proc"), std::process::id(), later());

        assert!(!scan.fds.iter().any(|fd| fd.pid == std::process::id()));
        drop(file);
    }

    #[test]
    fn a_link_that_is_not_deleted_or_cannot_be_stated_is_passed_over() {
        let proc = fixture();
        let fd = process(&proc, 12, b"app\0").join("fd");
        fs::create_dir_all(&fd).unwrap();
        let live = proc.join("live");
        fs::write(&live, "x").unwrap();
        symlink(&live, fd.join("3")).unwrap();
        symlink("/nowhere/gone (deleted)", fd.join("4")).unwrap();

        let scan = read_from(&proc, 0, later());

        assert_eq!(scan, OpenFdScan::default());
    }

    #[test]
    fn unreadable_fds_count_kernel_threads_and_gone_processes_do_not() {
        if fs::read_dir("/proc/1/fd").is_ok() {
            // Root reads every fd directory; the count cannot be shown.
            return;
        }
        let proc = fixture();
        for (pid, cmdline) in [(20, &b"sshd\0"[..]), (21, &b""[..])] {
            let fd = process(&proc, pid, cmdline).join("fd");
            fs::create_dir_all(&fd).unwrap();
            fs::set_permissions(&fd, fs::Permissions::from_mode(0o000)).unwrap();
        }
        // Gone: no fd directory at all.
        process(&proc, 22, b"x\0");
        fs::create_dir_all(proc.join("self-not-a-pid")).unwrap();

        let scan = read_from(&proc, 0, later());

        assert_eq!(scan.uninspected, 1);
        assert!(scan.fds.is_empty());
    }

    #[test]
    fn processes_past_the_deadline_count_as_not_inspected() {
        let proc = fixture();
        for pid in [30, 31] {
            fs::create_dir_all(process(&proc, pid, b"a\0").join("fd")).unwrap();
        }
        process(&proc, 32, b"");

        let scan = read_from(&proc, 0, Instant::now());

        assert_eq!(scan.uninspected, 2);
    }

    #[test]
    fn an_unreadable_proc_gives_an_empty_scan() {
        let scan = read_from(&fixture().join("missing"), 0, later());
        assert_eq!(scan, OpenFdScan::default());
    }
}
