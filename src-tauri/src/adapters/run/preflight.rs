//! A Step's preflight: whether the paths it acts on are still the ones the
//! user reviewed, read from the disk just before it would start.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use leteo_core::adapters::mountinfo::{self, Mount};
use leteo_core::domain::{
    fits, is_pseudo_fs, is_snapshot_identifier, protected_reason, protecting_entry,
    too_large_for_fs, PreflightResult, Protected, FLOOR_DIRS,
};

use super::exec::step_command;
use super::{PreflightContext, RunMove, RunStep};
use crate::adapters::{df, scan, worktrees};

/// Where the kernel lists the mounts Leteo sees now.
pub const MOUNTINFO: &str = "/proc/self/mountinfo";

/// The text of [`MOUNTINFO`] now. A byte that is not UTF-8 is replaced
/// rather than failing the read; see [`mountinfo::mount_points`].
pub fn read_mountinfo() -> io::Result<String> {
    fs::read(MOUNTINFO).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// What stops `step` from starting now, or [`PreflightResult::Ok`]: its
/// [`preflight_paths`], then, once every path passes, its
/// [`preflight_live`] as `/proc` reads now. Resolves home, reads the live
/// mount table through `read_mountinfo`, and `/proc` afresh, and asks
/// `helper_installed` as [`preflight_paths`] does, so it reflects the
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
        PreflightResult::Ok => preflight_live(step, ctx, &mounts, &ProcCwds::read(ctx.own_pid)),
        held => held,
    }
}

/// What stops `step`, whose [`preflight_paths`] passed, from starting now
/// by what other processes do, by what its tool would clean and, for a Move,
/// by the target's space, or [`PreflightResult::Ok`]. The first that holds is the result:
///
/// - a process in `procs` works inside the Step's paths: see [`in_use`];
/// - its command names no path and its tool would now clean another one than
///   the user was shown, or cannot say: see [`preflight_tool`];
/// - it removes an agent worktree that git would now refuse, or that holds
///   something the user was not shown: see [`worktrees::preflight`];
/// - a process in `procs` holds open a Move's source, or a single file the
///   Step removes, as a running VM holds its disk image, which `rm` and
///   libvirt would delete all the same:
///   [`PreflightResult::OpenBy`]; see [`ProcCwds::holding`];
/// - for a Move, its source does not fit in its target folder now: see
///   [`preflight_fit`].
///
/// Only a Move reads its target's space, so only a Move runs `df` here.
pub fn preflight_live(
    step: &RunStep,
    ctx: &PreflightContext,
    mounts: &MountPoints,
    procs: &ProcCwds,
) -> PreflightResult {
    let held = in_use(step, procs);
    if held != PreflightResult::Ok {
        return held;
    }
    let Some(moving) = &step.moving else {
        return match preflight_tool(step, ctx) {
            PreflightResult::Ok => match preflight_worktree(step) {
                PreflightResult::Ok => open_file(step, procs),
                refused => refused,
            },
            refused => refused,
        };
    };
    if let Some(open) = procs.holding(&moving.source) {
        return open;
    }
    preflight_fit(moving, ctx, mounts)
}

/// [`worktrees::preflight`] of the agent worktree `step` removes, if it
/// removes one.
fn preflight_worktree(step: &RunStep) -> PreflightResult {
    match (&step.worktree, step.item_paths.first()) {
        (Some(reviewed), Some(path)) => worktrees::preflight(path, reviewed),
        _ => PreflightResult::Ok,
    }
}

/// [`PreflightResult::OpenBy`] when a process holds open one of the files
/// `step` removes. A directory it removes is not looked into: [`in_use`]
/// covers a process working inside one.
fn open_file(step: &RunStep, procs: &ProcCwds) -> PreflightResult {
    step.removed_operands
        .iter()
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()))
        .find_map(|file| procs.holding(file))
        .unwrap_or(PreflightResult::Ok)
}

/// Whether the tool `step` runs still cleans the path the user was shown,
/// asked through `ctx`'s [`cleaned_dir`](PreflightContext::cleaned_dir).
///
/// A command such as `go clean -cache` names no path: go looks its cache up
/// when it runs, so a config changed since the Scan would clean a directory
/// nobody reviewed. Another directory than the Step's one Item path is
/// [`PreflightResult::ToolCleansElsewhere`], and a tool that cannot say is
/// [`PreflightResult::Unreadable`]. A command that names its path is not
/// asked about.
fn preflight_tool(step: &RunStep, ctx: &PreflightContext) -> PreflightResult {
    let mut paths = step.item_paths.iter();
    let Some(path) = paths.next() else {
        return PreflightResult::Ok;
    };
    match (ctx.cleaned_dir)(&step.argv, &ctx.home) {
        None => PreflightResult::Ok,
        Some(Ok(dir)) if dir == *path && paths.next().is_none() => PreflightResult::Ok,
        Some(Ok(cleans)) => PreflightResult::ToolCleansElsewhere {
            path: path.clone(),
            cleans,
        },
        Some(Err(error)) => PreflightResult::Unreadable {
            path: path.clone(),
            error,
        },
    }
}

/// The directory a tool says it would clean, or why it could not say.
pub type Cleans = Result<PathBuf, String>;

/// The directory `argv` would clean if it ran now, asked of the tool as the
/// Step would run it: the command is [`step_command`]'s, so its working
/// directory and environment are the Step's own. `None` when `argv` names
/// what it removes. The production [`PreflightContext::cleaned_dir`]; see
/// [`scan::cleaned_dir`].
pub fn cleaned_dir(argv: &[String], home: &Path) -> Option<Cleans> {
    scan::cleaned_dir(&scan::Machine::here(home), argv, &|program, args| {
        let argv: Vec<String> = [program.to_string_lossy().into_owned()]
            .into_iter()
            .chain(args.iter().map(ToString::to_string))
            .collect();
        // Never empty: it always starts with the program.
        step_command(&argv).unwrap_or_else(|| std::process::Command::new(program))
    })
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
///
/// The live table's mounts are also kept with their filesystem types, so a
/// Move's target folder is judged by the filesystem mounted there now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountPoints {
    /// Every mount point, or why the live table could not be read.
    points: Result<Vec<PathBuf>, PreflightResult>,
    /// The live table's mounts, in the kernel's order; none when it could
    /// not be read.
    live: Vec<Mount>,
}

impl MountPoints {
    /// The mount points of `ctx` and of the table `read_mountinfo` returns,
    /// sorted and without duplicates.
    pub fn read(
        ctx: &PreflightContext,
        read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    ) -> Self {
        let live = read_mountinfo()
            .map_err(|e| unreadable_table(e.to_string()))
            .and_then(|text| mountinfo::mounts(&text).map_err(|e| unreadable_table(e.to_string())));
        match live {
            Ok(live) => {
                let mut points = ctx.mount_points.clone();
                points.extend(live.iter().map(|mount| PathBuf::from(&mount.mount_point)));
                points.sort();
                points.dedup();
                Self {
                    points: Ok(points),
                    live,
                }
            }
            Err(unreadable) => Self {
                points: Err(unreadable),
                live: Vec::new(),
            },
        }
    }

    /// The type of the filesystem the live table mounts at `path`, a path
    /// with no symlink in it; see [`mountinfo::fs_type_at`]. When the table
    /// could not be read, or names no mount that holds `path`, the
    /// [`PreflightResult::Unreadable`] of [`MOUNTINFO`].
    fn fs_type_at(&self, path: &Path) -> Result<&str, PreflightResult> {
        self.mount_at(path).map(|mount| mount.fs_type.as_str())
    }

    /// The live table's mount that holds `path`, a path with no symlink in
    /// it; see [`mountinfo::mount_at`]. When the table could not be read,
    /// or names no mount that holds `path`, the
    /// [`PreflightResult::Unreadable`] of [`MOUNTINFO`].
    fn mount_at(&self, path: &Path) -> Result<&Mount, PreflightResult> {
        if let Err(unreadable) = &self.points {
            return Err(unreadable.clone());
        }
        mountinfo::mount_at(&self.live, path)
            .ok_or_else(|| unreadable_table(format!("no mount holds {}", path.display())))
    }
}

/// The [`PreflightResult::Unreadable`] of [`MOUNTINFO`], with `error`.
fn unreadable_table(error: String) -> PreflightResult {
    PreflightResult::Unreadable {
        path: PathBuf::from(MOUNTINFO),
        error,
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
/// A Move Step's source is its Item path and its removed operand, so it
/// meets every check above first; once they all pass, [`preflight_move`]
/// checks it as a file to move and its destination.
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
    let mount_points = match &mounts.points {
        Ok(points) => points,
        Err(unreadable) => return unreadable.clone(),
    };
    let items = step.item_paths.iter().map(|path| {
        let judged = step.occupied_paths.contains(path);
        (path, Some(&ctx.item_devs), judged)
    });
    let operands = step.removed_operands.iter().map(|path| (path, None, true));
    let paths = items
        .chain(operands)
        .map(|(path, devs, judged)| {
            let user = judged.then_some(&user);
            preflight_path(path, devs, homes, mount_points, user)
        })
        .find(|result| *result != PreflightResult::Ok)
        .unwrap_or(PreflightResult::Ok);
    match (&step.moving, paths) {
        (Some(moving), PreflightResult::Ok) => preflight_move(moving, ctx, homes, &user, mounts),
        (_, result) => result,
    }
}

/// One side of a same-device check: a file or folder as lstat reads it
/// now, and the folder that holds it, resolved now with no symlink in it.
/// For a target folder, `dir` is the folder itself.
#[derive(Debug, Clone, Copy)]
pub struct OnDevice<'a> {
    /// The resolved folder that holds it, or is it.
    pub dir: &'a Path,
    /// Its lstat now.
    pub meta: &'a fs::Metadata,
}

/// Whether `source` and `folder` are on one filesystem, where a move frees
/// nothing (D271): lstat's `st_dev` of each is the same, or the live mounts
/// in `mounts` that hold their `dir`s have the same device. Each btrfs
/// subvolume has its own `st_dev`, but every subvolume and bind mount of
/// one filesystem shares its mountinfo `major:minor`, so a folder on
/// another subvolume of the source's filesystem is on its device. The
/// production [`PreflightContext::same_device`].
///
/// # Errors
///
/// When the `st_dev`s differ and the table could not be read, or names no
/// mount that holds either `dir`, the [`PreflightResult::Unreadable`] of
/// [`MOUNTINFO`]: never a different device.
pub fn same_device(
    source: OnDevice<'_>,
    folder: OnDevice<'_>,
    mounts: &MountPoints,
) -> Result<bool, PreflightResult> {
    if source.meta.dev() == folder.meta.dev() {
        return Ok(true);
    }
    let source_mount = mounts.mount_at(source.dir)?;
    let folder_mount = mounts.mount_at(folder.dir)?;
    Ok(source_mount.device == folder_mount.device)
}

/// What stops a Move Step from copying `moving.source` to
/// `moving.destination` now, once the source's own path checks passed, or
/// [`PreflightResult::Ok`]. The target folder is the destination's parent.
/// Nothing is followed but the folder's ancestors, and nothing is created:
/// a missing folder is refused, never made (D265). The first that holds is
/// the result:
///
/// - lstat finds the source is not a regular file:
///   [`PreflightResult::NotAFile`];
/// - lstat finds something at the destination, which is never overwritten
///   (D267): [`PreflightResult::DestinationExists`];
/// - lstat finds no target folder, or a non-directory among its
///   ancestors: [`PreflightResult::DestinationParentMissing`];
/// - the target folder is a symlink: [`PreflightResult::Symlink`] naming
///   the folder;
/// - the target folder is not a directory:
///   [`PreflightResult::DestinationNotDirectory`];
/// - the folder as named or as resolved is or is under a floor directory
///   of one of `homes`, or then one of `user`'s protected paths:
///   [`PreflightResult::Protected`] naming the folder; see
///   [`destination_protected`];
/// - `ctx`'s [`same_device`](PreflightContext::same_device), given the
///   source's resolved parent, the resolved folder and the live table in
///   `mounts`, says the source and the folder are on one filesystem, where
///   a move frees nothing: [`PreflightResult::DestinationSameDevice`].
///
/// Any other lstat or canonicalize failure is
/// [`PreflightResult::Unreadable`] of the path it was read for, and a
/// same-device check that cannot read the mount table is its error.
///
/// Whether a process holds the source open and whether it fits in the
/// folder are read later, by [`preflight_live`], so the whole-Run check of
/// [`preflight_paths`] reads neither `/proc` nor `df`.
fn preflight_move(
    moving: &RunMove,
    ctx: &PreflightContext,
    homes: &[PathBuf],
    user: &UserEntries<'_>,
    mounts: &MountPoints,
) -> PreflightResult {
    let unreadable = |path: &Path, e: io::Error| PreflightResult::Unreadable {
        path: path.to_path_buf(),
        error: e.to_string(),
    };
    // Gone, or a missing or non-directory ancestor: nothing is there.
    let absent = |e: &io::Error| {
        matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        )
    };
    let source = match fs::symlink_metadata(&moving.source) {
        Ok(meta) if meta.file_type().is_file() => meta,
        Ok(_) => {
            return PreflightResult::NotAFile {
                path: moving.source.clone(),
            }
        }
        Err(e) => return unreadable(&moving.source, e),
    };
    match fs::symlink_metadata(&moving.destination) {
        Ok(_) => {
            return PreflightResult::DestinationExists {
                path: moving.destination.clone(),
            }
        }
        Err(e) if absent(&e) => {}
        Err(e) => return unreadable(&moving.destination, e),
    }
    let Some(folder) = moving.destination.parent() else {
        // The Plan joins a file name to the folder, so this never holds.
        return PreflightResult::DestinationParentMissing {
            path: moving.destination.clone(),
        };
    };
    let folder_meta = match fs::symlink_metadata(folder) {
        Err(e) if absent(&e) => {
            return PreflightResult::DestinationParentMissing {
                path: folder.to_path_buf(),
            }
        }
        Err(e) => return unreadable(folder, e),
        Ok(meta) if meta.file_type().is_symlink() => {
            return PreflightResult::Symlink {
                path: folder.to_path_buf(),
            }
        }
        Ok(meta) if !meta.is_dir() => {
            return PreflightResult::DestinationNotDirectory {
                path: folder.to_path_buf(),
            }
        }
        Ok(meta) => meta,
    };
    let resolved = match fs::canonicalize(folder) {
        Ok(resolved) => resolved,
        Err(e) => return unreadable(folder, e),
    };
    if let Some(protected) = destination_protected(folder, &resolved, homes, user) {
        return PreflightResult::Protected {
            path: folder.to_path_buf(),
            resolved,
            protected,
        };
    }
    // The Plan's source is absolute, so it always has a parent.
    let source_dir = moving.source.parent().unwrap_or(Path::new("/"));
    let source_dir = match fs::canonicalize(source_dir) {
        Ok(resolved) => resolved,
        Err(e) => return unreadable(source_dir, e),
    };
    let on = |dir, meta| OnDevice { dir, meta };
    match (ctx.same_device)(
        on(&source_dir, &source),
        on(&resolved, &folder_meta),
        mounts,
    ) {
        Ok(true) => PreflightResult::DestinationSameDevice {
            path: folder.to_path_buf(),
        },
        Ok(false) => PreflightResult::Ok,
        Err(unreadable) => unreadable,
    }
}

/// The bytes available on the filesystem of the target `folder` now, by
/// one [`df::avail`] reading; `None` when `df` gives none or `folder` is
/// not UTF-8, which `df`'s argv cannot carry. The production
/// [`PreflightContext::target_avail`].
pub fn target_avail(folder: &Path) -> Option<u64> {
    let folder = folder.to_str()?.to_owned();
    df::avail(&[folder]).into_iter().next().flatten()
}

/// Whether `moving`'s source fits in its target folder now, by the fit rule
/// of D266: [`PreflightResult::Ok`] when it does. `needed` is the source's
/// length as lstat reads it now, its apparent length, which a sparse file
/// may grow to on a target that cannot keep it sparse. The folder's
/// filesystem type is that of the live mount table in `mounts` at the
/// folder as resolved, and its available bytes those `ctx`'s
/// [`target_avail`](PreflightContext::target_avail) reads now.
///
/// - a pseudo filesystem the move target picker leaves out, such as
///   `tmpfs` or a `fuse.*` mount: [`PreflightResult::DestinationPseudoFs`],
///   so a typed folder is held to the picker's rule (D270); see
///   [`is_pseudo_fs`];
/// - a filesystem that cannot hold a file of `needed` bytes, `vfat` over
///   4 GiB − 1: [`PreflightResult::DestinationTooLarge`], whatever its
///   space; see [`too_large_for_fs`];
/// - `needed` and the headroom do not fit in the available bytes:
///   [`PreflightResult::NoSpace`]; see [`fits`].
///
/// It fails closed: a source or folder that cannot be read now, a table
/// with no mount that holds the folder, or no available bytes read is
/// [`PreflightResult::Unreadable`], never a fit.
fn preflight_fit(
    moving: &RunMove,
    ctx: &PreflightContext,
    mounts: &MountPoints,
) -> PreflightResult {
    let unreadable = |path: &Path, error: String| PreflightResult::Unreadable {
        path: path.to_path_buf(),
        error,
    };
    let Some(folder) = moving.destination.parent() else {
        // The Plan joins a file name to the folder, so this never holds.
        return PreflightResult::DestinationParentMissing {
            path: moving.destination.clone(),
        };
    };
    let needed = match fs::symlink_metadata(&moving.source) {
        Ok(meta) => meta.len(),
        Err(e) => return unreadable(&moving.source, e.to_string()),
    };
    let resolved = match fs::canonicalize(folder) {
        Ok(resolved) => resolved,
        Err(e) => return unreadable(folder, e.to_string()),
    };
    let fs_type = match mounts.fs_type_at(&resolved) {
        Ok(fs_type) => fs_type,
        Err(unreadable) => return unreadable,
    };
    if is_pseudo_fs(fs_type) {
        return PreflightResult::DestinationPseudoFs {
            path: folder.to_path_buf(),
            fs_type: fs_type.to_owned(),
        };
    }
    if too_large_for_fs(needed, fs_type) {
        return PreflightResult::DestinationTooLarge {
            path: folder.to_path_buf(),
            needed,
            fs_type: fs_type.to_owned(),
        };
    }
    let Some(avail) = (ctx.target_avail)(folder) else {
        return unreadable(folder, "df gave no available bytes".to_owned());
    };
    if fits(needed, avail, fs_type) {
        PreflightResult::Ok
    } else {
        PreflightResult::NoSpace {
            path: folder.to_path_buf(),
            needed,
            avail,
        }
    }
}

/// Why writing a file into the target `folder`, as named or as `resolved`,
/// is protected, if it is: [`Protected::Floor`] when either form is or is
/// under one of `homes` joined to a [`FLOOR_DIRS`] entry, else
/// [`Protected::User`] when either is or is under one of `user`'s forms,
/// naming the entry as stored.
///
/// Unlike [`protected_reason`], which guards a removal, a folder that
/// merely holds a floor directory, a protected path or a mount point is
/// not refused: a new file written into it touches none of them, and a
/// target Volume's mount point is the folder a move is offered by default
/// (D265).
fn destination_protected(
    folder: &Path,
    resolved: &Path,
    homes: &[PathBuf],
    user: &UserEntries<'_>,
) -> Option<Protected> {
    let forms = [folder, resolved];
    let floor = forms.iter().find_map(|form| {
        homes
            .iter()
            .flat_map(|home| FLOOR_DIRS.iter().map(move |dir| home.join(dir)))
            .find(|floor| form.starts_with(floor))
    });
    if let Some(floor) = floor {
        return Some(Protected::Floor { floor });
    }
    forms
        .iter()
        .find_map(|form| user.forms.iter().find(|entry| form.starts_with(entry)))
        .map(|entry| {
            user.as_stored(Protected::User {
                protected_path: entry.clone(),
            })
        })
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
/// `/proc` once, so a pass over many Steps sweeps it once. Those processes
/// are the ones whose open files [`holding`](Self::holding) reads, for a
/// Move or a `virsh vol-delete` only.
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
            Some(PreflightResult::InUse {
                pid: *pid,
                comm: comm(&dir),
                cwd: cwd.clone(),
            })
        })
    }

    /// The first process that holds `file` open, as
    /// [`PreflightResult::OpenBy`] naming `file` as given: one of whose
    /// `fd` entries, read now, links to `file` as resolved now (as given
    /// when it cannot be resolved). A running VM holds its disk image so,
    /// not as a working directory.
    ///
    /// Only the processes listed when `self` was read are looked at, so
    /// Leteo's own is never one; a process whose `fd` cannot be read, gone
    /// since or not this user's, is passed over.
    pub fn holding(&self, file: &Path) -> Option<PreflightResult> {
        let target = fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
        self.cwds.iter().find_map(|(pid, _)| {
            let dir = self.proc.join(pid.to_string());
            let open = fs::read_dir(dir.join("fd"))
                .ok()?
                .flatten()
                .any(|fd| fs::read_link(fd.path()).is_ok_and(|link| link == target));
            open.then(|| PreflightResult::OpenBy {
                path: file.to_path_buf(),
                pid: *pid,
                comm: comm(&dir),
            })
        })
    }
}

/// The name of the process whose `/proc` entry is `dir`, or empty when it
/// cannot be read.
pub(super) fn comm(dir: &Path) -> String {
    fs::read_to_string(dir.join("comm"))
        .unwrap_or_default()
        .trim_end()
        .to_owned()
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
