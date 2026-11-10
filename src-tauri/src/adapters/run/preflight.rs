//! A Step's preflight: whether the paths it acts on are still the ones the
//! user reviewed, read from the disk just before it would start.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use leteo_core::adapters::mountinfo;
use leteo_core::domain::{
    is_snapshot_identifier, protected_reason, protecting_entry, PreflightResult, Protected,
};

use super::{PreflightContext, RunStep};

/// Where the kernel lists the mounts Leteo sees now.
pub const MOUNTINFO: &str = "/proc/self/mountinfo";

/// The text of [`MOUNTINFO`] now. A byte that is not UTF-8 is replaced
/// rather than failing the read; see [`mountinfo::mount_points`].
pub fn read_mountinfo() -> io::Result<String> {
    fs::read(MOUNTINFO).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// What stops `step` from starting now, or [`PreflightResult::Ok`]: its
/// [`preflight_paths`], then, once every path passes, whether a process
/// holds it ([`in_use`]) as `/proc` reads now. Resolves home, reads the
/// live mount table through `read_mountinfo`, and `/proc` afresh, and
/// asks `helper_installed` as [`preflight_paths`] does, so it reflects the
/// moment it is called; a pass over many Steps takes one [`MountPoints`]
/// and one [`ProcCwds`] and resolves home once instead.
pub fn preflight_step(
    step: &RunStep,
    ctx: &PreflightContext,
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    helper_installed: &mut dyn FnMut() -> bool,
) -> PreflightResult {
    let mounts = MountPoints::read(ctx, read_mountinfo);
    match preflight_paths(step, ctx, &homes(&ctx.home), &mounts, helper_installed) {
        PreflightResult::Ok => in_use(step, &ProcCwds::read(ctx.own_pid)),
        held => held,
    }
}

/// The mount points one preflight pass checks paths against: every one the
/// Scan knew of and every one in the live mount table, read once for the
/// pass. A mount made since the Scan is among them, so a path that is or
/// holds one is protected even when it is a bind mount of the same
/// filesystem, which `--one-file-system` would cross into.
///
/// When the live table cannot be read or parsed the pass fails closed:
/// every path's preflight is the [`PreflightResult::Unreadable`] of
/// [`MOUNTINFO`], never a check against the Scan's mount points alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountPoints(Result<Vec<PathBuf>, PreflightResult>);

impl MountPoints {
    /// The mount points of `ctx` and of the table `read_mountinfo` returns,
    /// sorted and without duplicates.
    pub fn read(
        ctx: &PreflightContext,
        read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    ) -> Self {
        let unreadable = |error: String| PreflightResult::Unreadable {
            path: PathBuf::from(MOUNTINFO),
            error,
        };
        let live = read_mountinfo()
            .map_err(|e| unreadable(e.to_string()))
            .and_then(|text| mountinfo::mount_points(&text).map_err(|e| unreadable(e.to_string())));
        Self(live.map(|live| {
            let mut points = ctx.mount_points.clone();
            points.extend(live.into_iter().map(PathBuf::from));
            points.sort();
            points.dedup();
            points
        }))
    }
}

/// `home` as named and, when it differs, as resolved now: what
/// [`preflight_paths`] checks protected paths against, and the one prefix
/// a path may resolve through.
pub fn homes(home: &Path) -> Vec<PathBuf> {
    let mut homes = vec![home.to_path_buf()];
    if let Ok(resolved) = fs::canonicalize(home) {
        if resolved != home {
            homes.push(resolved);
        }
    }
    homes
}

/// Whether the paths `step` acts on are still the ones the Scan saw, with
/// `homes` from [`homes`] and `mounts` from [`MountPoints::read`]. Never
/// reads `/proc` or the mount table.
///
/// A Gate's paths are checked against the user's protected paths only: its
/// helper acts on them as root, and the other checks below guard a removal
/// made as the user, which would refuse system paths. When an Item path or
/// a removed operand, as named or, when it resolves, as resolved, is, is
/// under, or holds one of `ctx`'s protected paths, the Gate is
/// [`PreflightResult::Protected`] with [`Protected::User`] naming the entry
/// as stored, which refuses the whole Run as for any Step; `resolved` is
/// the path as named when it cannot be resolved. Otherwise, whatever its
/// paths and `mounts` are, it is [`PreflightResult::GateAsksPolkit`] when
/// `helper_installed` says the helper is installed and
/// [`PreflightResult::GateNeedsPackage`] when not; `helper_installed` is
/// asked only for such a Gate.
///
/// When the live mount table could not be read, any other Step is the
/// [`PreflightResult::Unreadable`] `mounts` holds. Otherwise each Item
/// path, then each removed operand, is checked in turn and the first that
/// is not ok is the result:
///
/// - a snapshot's identifier, `snapper:<config>/<n>` (D247), names nothing
///   on disk, so no Step but a Gate acts on it: [`PreflightResult::DeviceUnknown`],
///   with nothing read;
/// - lstat finds nothing: [`PreflightResult::Missing`];
/// - lstat finds a symlink: [`PreflightResult::Symlink`];
/// - lstat or canonicalize fails otherwise: [`PreflightResult::Unreadable`];
/// - [`protected_reason`] refuses the path as named or as resolved, against
///   each of `homes` and every one of `mounts`: [`PreflightResult::Protected`].
///   An unsafe path or a floor directory is the reason before any user
///   protected path, whichever form of the path it is found by;
/// - the path as named or as resolved is, is under, or holds one of `ctx`'s
///   protected paths, each as stored and as resolved now (as stored alone
///   when it cannot be resolved): [`PreflightResult::Protected`] with
///   [`Protected::User`] naming the entry as stored;
/// - the path resolves elsewhere than as named, beyond one of `homes` as
///   named resolving to another of them: [`PreflightResult::ResolvesElsewhere`];
/// - for an Item path only, the Scan recorded no device for it:
///   [`PreflightResult::DeviceUnknown`], or another device than lstat's:
///   [`PreflightResult::DeviceChanged`]. A removed operand has no recorded
///   device of its own.
///
/// The two protection checks are skipped for an Item path that is not
/// among the Step's [`occupied_paths`](RunStep::occupied_paths): a grouped
/// Item's, such as the `~/.cache` remainder at `~/.cache` or a
/// `__pycache__` aggregate at its repository root, which removes only its
/// operands. Those are among its removed operands, so each is judged in
/// full, and what lies beside them, a protected path or, for a dotfiles
/// repository, home itself, never refuses the Step. Every other check still
/// holds for that Item path.
///
/// A symlink is reported as one before its device is compared, and a
/// protected path as protected, which refuses a whole Run, rather than as
/// moved or as resolving elsewhere.
///
/// The resolved path detects a protected target and a symlinked ancestor;
/// the Step still acts on the path as named, and never through a symlink
/// but home's own. Mount points are compared as the kernel lists them, the
/// Scan's and the live table's alike: the kernel's mount table already
/// names each mount by its resolved path, so none is resolved again.
pub fn preflight_paths(
    step: &RunStep,
    ctx: &PreflightContext,
    homes: &[PathBuf],
    mounts: &MountPoints,
    helper_installed: &mut dyn FnMut() -> bool,
) -> PreflightResult {
    let user = UserEntries::now(&ctx.protected_paths);
    if step.gated {
        return match gate_protected(step, &user) {
            Some(protected) => protected,
            None if helper_installed() => PreflightResult::GateAsksPolkit,
            None => PreflightResult::GateNeedsPackage,
        };
    }
    let mount_points = match &mounts.0 {
        Ok(points) => points,
        Err(unreadable) => return unreadable.clone(),
    };
    let items = step.item_paths.iter().map(|path| {
        let judged = step.occupied_paths.contains(path);
        (path, Some(&ctx.item_devs), judged)
    });
    let operands = step.removed_operands.iter().map(|path| (path, None, true));
    items
        .chain(operands)
        .map(|(path, devs, judged)| {
            let user = judged.then_some(&user);
            preflight_path(path, devs, homes, mount_points, user)
        })
        .find(|result| *result != PreflightResult::Ok)
        .unwrap_or(PreflightResult::Ok)
}

/// [`PreflightResult::InUse`] when a process in `procs` works inside one of
/// `step`'s [`occupied_paths`](RunStep::occupied_paths) or project roots,
/// each as resolved now, else [`PreflightResult::Ok`]. Held is not failed.
///
/// A grouped Item is judged by the operands it removes, not by its own
/// path: a process working beside them, in the repository a `__pycache__`
/// aggregate sits at or anywhere in a dotfiles home, does not hold it. Any
/// other Item occupies its own path. A snapshot's identifier names no
/// directory, so no process works inside it.
pub fn in_use(step: &RunStep, procs: &ProcCwds) -> PreflightResult {
    let trees: Vec<PathBuf> = step
        .occupied_paths
        .iter()
        .chain(&step.project_roots)
        .filter(|path| !is_snapshot_identifier(path))
        .map(|path| fs::canonicalize(path).unwrap_or_else(|_| path.clone()))
        .collect();
    procs.inside(&trees).unwrap_or(PreflightResult::Ok)
}

/// The working directory of every process but Leteo's own, read from
/// `/proc` once, so a pass over many Steps sweeps it once.
///
/// A process this one may not inspect, such as another user's, or one that
/// exits mid-read is passed over, so only what can be seen holds a Step.
#[derive(Debug)]
pub struct ProcCwds {
    /// The `/proc` the entries were read from, read again for a match.
    proc: PathBuf,
    /// Each process's pid and working directory, in `/proc` order.
    cwds: Vec<(u32, PathBuf)>,
}

impl ProcCwds {
    /// The working directories in `/proc` now, but `own_pid`'s.
    pub fn read(own_pid: u32) -> Self {
        Self::read_from(Path::new("/proc"), own_pid)
    }

    /// The working directories in the `/proc` at `proc`, but `own_pid`'s.
    /// An entry that is no pid or whose `cwd` cannot be read is passed
    /// over; an unreadable `proc` lists none.
    pub fn read_from(proc: &Path, own_pid: u32) -> Self {
        let cwds = fs::read_dir(proc)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
                if pid == own_pid {
                    return None;
                }
                let cwd = fs::read_link(proc.join(entry.file_name()).join("cwd")).ok()?;
                Some((pid, cwd))
            })
            .collect();
        Self {
            proc: proc.to_path_buf(),
            cwds,
        }
    }

    /// The first process whose working directory is inside one of `trees`,
    /// as [`PreflightResult::InUse`].
    ///
    /// Only a match is read again. A working directory removed since the
    /// process entered it is no longer in any tree: the kernel names it
    /// with a ` (deleted)` suffix, which may still read as inside one, so
    /// it is told apart by its zero link count. A process gone since the
    /// snapshot is passed over the same way.
    fn inside(&self, trees: &[PathBuf]) -> Option<PreflightResult> {
        self.cwds.iter().find_map(|(pid, cwd)| {
            if !trees.iter().any(|tree| cwd.starts_with(tree)) {
                return None;
            }
            let dir = self.proc.join(pid.to_string());
            if fs::metadata(dir.join("cwd")).ok()?.nlink() == 0 {
                return None;
            }
            let comm = fs::read_to_string(dir.join("comm")).unwrap_or_default();
            Some(PreflightResult::InUse {
                pid: *pid,
                comm: comm.trim_end().to_owned(),
                cwd: cwd.clone(),
            })
        })
    }
}

/// The user's protected paths one preflight checks against: each entry as
/// stored, then each one that resolves now to another path as resolved,
/// with the entry as stored that each form stands for.
struct UserEntries<'a> {
    /// Every form, the entries as stored first.
    forms: Vec<PathBuf>,
    /// The entry as stored of each of `forms`, at the same index.
    entries: Vec<&'a PathBuf>,
}

impl<'a> UserEntries<'a> {
    /// `entries` as stored and as resolved now. An entry that cannot be
    /// resolved, gone or unreadable, is checked as stored alone.
    fn now(entries: &'a [PathBuf]) -> Self {
        let resolved = entries.iter().filter_map(|entry| {
            fs::canonicalize(entry)
                .ok()
                .filter(|resolved| resolved != entry)
                .map(|resolved| (resolved, entry))
        });
        let (forms, entries) = entries
            .iter()
            .map(|entry| (entry.clone(), entry))
            .chain(resolved)
            .unzip();
        Self { forms, entries }
    }

    /// `protected`, with a [`Protected::User`] found by a resolved form
    /// naming the entry as stored instead.
    fn as_stored(&self, protected: Protected) -> Protected {
        match protected {
            Protected::User { protected_path } => Protected::User {
                protected_path: self
                    .forms
                    .iter()
                    .zip(&self.entries)
                    .find(|(form, _)| **form == protected_path)
                    .map_or(protected_path, |(_, entry)| (*entry).clone()),
            },
            other => other,
        }
    }
}

/// The first of a Gate's Item paths, then removed operands, that the user
/// protects, as [`PreflightResult::Protected`]: see [`preflight_paths`]. A
/// path that cannot be resolved, gone or unreadable, or a snapshot's
/// identifier, is checked as named alone.
fn gate_protected(step: &RunStep, user: &UserEntries<'_>) -> Option<PreflightResult> {
    step.item_paths
        .iter()
        .chain(&step.removed_operands)
        .find_map(|path| {
            let resolved = resolve(path).unwrap_or_else(|_| path.clone());
            let entry = [path, &resolved]
                .into_iter()
                .find_map(|candidate| protecting_entry(candidate, &user.forms))?;
            let protected = user.as_stored(Protected::User {
                protected_path: entry.clone(),
            });
            Some(PreflightResult::Protected {
                path: path.clone(),
                resolved,
                protected,
            })
        })
}

/// The preflight of one path, an Item path when `devs` holds the devices
/// the Scan recorded, against the user's protected paths in `user`: see
/// [`preflight_paths`]. With no `user`, the path is not judged protected at
/// all, as for a grouped Item's own path.
fn preflight_path(
    path: &Path,
    devs: Option<&BTreeMap<PathBuf, u64>>,
    homes: &[PathBuf],
    mount_points: &[PathBuf],
    user: Option<&UserEntries<'_>>,
) -> PreflightResult {
    // A snapshot's identifier names nothing on disk, so nothing shows it
    // unchanged; only a Gate's helper can check it.
    if is_snapshot_identifier(path) {
        return PreflightResult::DeviceUnknown {
            path: path.to_path_buf(),
        };
    }
    let unreadable = |e: io::Error| PreflightResult::Unreadable {
        path: path.to_path_buf(),
        error: e.to_string(),
    };
    let now = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return PreflightResult::Missing {
                path: path.to_path_buf(),
            }
        }
        Err(e) => return unreadable(e),
        Ok(meta) if meta.file_type().is_symlink() => {
            return PreflightResult::Symlink {
                path: path.to_path_buf(),
            }
        }
        Ok(meta) => meta.dev(),
    };
    let resolved = match fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(e) => return unreadable(e),
    };
    // Every form is checked without the user's entries first, so an unsafe
    // path or a floor directory is the reason before a user entry is.
    let protected = user.and_then(|user| {
        [&[][..], &user.forms]
            .into_iter()
            .find_map(|entries| {
                [path, resolved.as_path()]
                    .into_iter()
                    .find_map(|candidate| {
                        homes.iter().find_map(|home| {
                            protected_reason(candidate, home, mount_points, entries)
                        })
                    })
            })
            .map(|protected| user.as_stored(protected))
    });
    if let Some(protected) = protected {
        return PreflightResult::Protected {
            path: path.to_path_buf(),
            resolved,
            protected,
        };
    }
    if !resolves_as_named(path, &resolved, homes) {
        return PreflightResult::ResolvesElsewhere {
            path: path.to_path_buf(),
            resolved,
        };
    }
    let Some(devs) = devs else {
        return PreflightResult::Ok;
    };
    match devs.get(path) {
        None => PreflightResult::DeviceUnknown {
            path: path.to_path_buf(),
        },
        Some(&recorded) if recorded != now => PreflightResult::DeviceChanged {
            path: path.to_path_buf(),
            recorded,
            now,
        },
        Some(_) => PreflightResult::Ok,
    }
}

/// `path` with symlinks resolved now, but a snapshot's identifier as named:
/// it names nothing on disk, so it is never read relative to the working
/// directory.
fn resolve(path: &Path) -> io::Result<PathBuf> {
    if is_snapshot_identifier(path) {
        return Ok(path.to_path_buf());
    }
    fs::canonicalize(path)
}

/// Whether `path` resolves to itself, or, under one of `homes`, to the same
/// place under another of them: home's own resolved prefix is the one
/// symlink a scanned path may pass through, since a Scan never follows one.
fn resolves_as_named(path: &Path, resolved: &Path, homes: &[PathBuf]) -> bool {
    resolved == path
        || homes
            .iter()
            .filter_map(|home| path.strip_prefix(home).ok())
            .any(|rest| homes.iter().any(|home| resolved == home.join(rest)))
}
