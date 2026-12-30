use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use super::fingerprint::Encoder;
use super::{
    cargo_build_dir_config, display_argv, uninstalls_exactly, Category, CleanMethod, Fingerprint,
    Item, ItemId, OpError, OwnerKind, PrivilegedOp, ScanResult, TOOLCHAIN_MANAGERS,
};

/// Names one Step of a [`Plan`]: its 1-based position in [`Plan::steps`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct StepId(pub(crate) u32);

impl StepId {
    /// The id as a number; the first Step is `1`.
    pub fn get(&self) -> u32 {
        self.0
    }
}

/// What a Step runs. Every argv runs without a shell; there is deliberately
/// no kind that holds a shell string.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum StepKind {
    /// One argv, run as the user.
    UserCommand {
        /// The full argv, program first.
        argv: Vec<String>,
    },
    /// Several argvs, run as the user in order, each only after the one
    /// before it exits zero: a user-level [`CleanMethod`] with more than one
    /// command, such as [`CleanMethod::RemoveReadOnlyTree`]'s `chmod` then
    /// `rm`.
    UserCommands {
        /// The argvs, program first, in the order they run.
        argvs: Vec<Vec<String>>,
    },
    /// A validated op, run as root through polkit: a Gate.
    Privileged {
        /// The op to run.
        op: PrivilegedOp,
    },
    /// Copy-verify-remove of one file, run as the user and approved at the
    /// Review sheet, not a Gate (D262). `argvs` are exactly the four pinned
    /// ones of D264, in the order they run: `cp`, `sync`, `cmp`, then
    /// `rm -- <source>`. The Run stops at the first non-zero exit, so the
    /// source is removed only once the copy is synced and verified.
    Move {
        /// The moved file: the Item's path.
        source: PathBuf,
        /// Where it is copied to: the target folder joined with the
        /// source's file name.
        destination: PathBuf,
        /// The four argvs, program first, in order.
        argvs: Vec<Vec<String>>,
    },
}

/// A move the user asked for: the Item's file is copied into `target_dir`,
/// verified, then removed from where it was (D261, D264, D265).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveRequest {
    /// The Item to move.
    pub item: ItemId,
    /// The folder the file is copied into; it must already exist (D265).
    pub target_dir: PathBuf,
}

/// A move as the webview sends it, `{ path, targetDir }`: the Item at
/// `path` in the stored Scan, copied into `target_dir`. The Run adapter
/// maps `path` to its Item the way it maps a selected path, then plans a
/// [`MoveRequest`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MovePath {
    /// The Item's path in the stored Scan.
    pub path: PathBuf,
    /// The folder the file is copied into.
    pub target_dir: PathBuf,
}

/// One action in a [`Plan`], covering one or more Items that run the same
/// command.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    id: StepId,
    title: String,
    category: Category,
    item_ids: Vec<ItemId>,
    item_paths: Vec<PathBuf>,
    display: String,
    kind: StepKind,
    needs_root: bool,
    expected_bytes: u64,
    depends_on: Vec<StepId>,
    /// Read by the Run's in-use check only, so it is not part of the
    /// pinned JSON shape.
    #[serde(skip)]
    project_roots: Vec<PathBuf>,
}

impl Step {
    /// The Step's position in its Plan.
    pub fn id(&self) -> StepId {
        self.id
    }

    /// The distinct labels of the covered Items, in id order, joined by `", "`.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The Category every covered Item is listed under.
    pub fn category(&self) -> Category {
        self.category
    }

    /// The covered Items, in ascending order.
    pub fn item_ids(&self) -> &[ItemId] {
        &self.item_ids
    }

    /// The covered Items' paths, in the same order as [`Step::item_ids`].
    pub fn item_paths(&self) -> &[PathBuf] {
        &self.item_paths
    }

    /// The exact command line shown to the user: [`CleanMethod::display`] of
    /// the covered Items, or of the merged op for merged `SnapperDelete`
    /// Items. A Move Step shows its four argvs, one quoted line each, joined
    /// by `\n`. Shown only, never run.
    pub fn display(&self) -> &str {
        &self.display
    }

    /// What the Step runs.
    pub fn kind(&self) -> &StepKind {
        &self.kind
    }

    /// Whether the Step runs as root, which makes it a Gate. True exactly
    /// when [`Step::kind`] is [`StepKind::Privileged`].
    pub fn needs_root(&self) -> bool {
        self.needs_root
    }

    /// The covered Items' sizes summed, saturating at `u64::MAX`.
    pub fn expected_bytes(&self) -> u64 {
        self.expected_bytes
    }

    /// The Steps that must finish before this one. Each comes earlier in the
    /// Plan, and a user-level Step never depends on a gated one.
    pub fn depends_on(&self) -> &[StepId] {
        &self.depends_on
    }

    /// The trees this Step removes, read from its argv as the Plan's
    /// remove-path refusals read them: the `rm` operands, the `find`
    /// starting points, the `cargo clean --target-dir`, the
    /// `uv cache clean --cache-dir`, the `pip cache purge --cache-dir` and the
    /// `virsh vol-delete` volume and the `git worktree remove` worktree.
    /// A `RemoveTree` Item's path shows up as its `rm` operand, a
    /// `RemoveReadOnlyTree` Item's as its `chmod` and `rm` operand, once, and
    /// a Move
    /// Step's source as the operand of its final `rm --`; its destination
    /// is written, never removed. Empty for a gated Step and for a command
    /// that names no tree, such as `gio trash --empty`, a `docker … prune`,
    /// a `go clean` or a toolchain uninstall, whose tree is the Step's Item
    /// path.
    pub fn removed_operands(&self) -> Vec<PathBuf> {
        match &self.kind {
            StepKind::UserCommand { argv } => match command_trees(argv) {
                Ok(Some(trees)) => trees.into_iter().map(PathBuf::from).collect(),
                _ => Vec::new(),
            },
            StepKind::UserCommands { argvs } => {
                let mut trees: Vec<PathBuf> = Vec::new();
                for argv in argvs {
                    if let Ok(Some(found)) = command_trees(argv) {
                        for tree in found.into_iter().map(PathBuf::from) {
                            if !trees.contains(&tree) {
                                trees.push(tree);
                            }
                        }
                    }
                }
                trees
            }
            StepKind::Privileged { .. } => Vec::new(),
            StepKind::Move { source, .. } => vec![source.clone()],
        }
    }

    /// The projects the covered Items belong to, for the Run's in-use check:
    /// each covered Item's [`Owner::group`](super::Owner::group) when set,
    /// except a linked worktree's, whose group is the main repository, then
    /// the directory of each `cargo clean --manifest-path`. The Scan's home
    /// and its ancestors are left out, so a dotfiles repository at home does
    /// not hold every Step. Each path appears once, in that order.
    pub fn project_roots(&self) -> Vec<PathBuf> {
        self.project_roots.clone()
    }

    /// The total order Steps sort by inside their group.
    fn sort_key(&self) -> (Category, Reverse<u64>, &str, Option<ItemId>) {
        (
            self.category,
            Reverse(self.expected_bytes),
            &self.display,
            self.item_ids.first().copied(),
        )
    }
}

/// The Steps that remove a selection of Items, in the order they run.
///
/// A Plan exists only through [`Plan::from_selection`], so it is never
/// deserialised.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    steps: Vec<Step>,
    fingerprint: Fingerprint,
}

/// Why a remove path in [`PlanError::UnsafeRemovePath`], or a move's
/// target folder in [`PlanError::UnsafeMoveTarget`], was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnsafePath {
    /// The path is `/`.
    Root,
    /// The path is the home directory.
    Home,
    /// The path holds the home directory.
    HomeAncestor,
    /// The path is a mount point.
    MountRoot,
    /// The path holds a mount point, so removing it would reach another
    /// filesystem.
    HoldsMountPoint,
    /// The path is not absolute.
    Relative,
    /// The path has a `..` component.
    ParentComponent,
    /// The path is not valid UTF-8.
    NonUtf8,
    /// The command names no path, so it would act on the working directory.
    MissingOperand,
    /// The path has a trailing `/`, a `//` or a `.` component. The checks
    /// compare it as a [`Path`], which drops these, but the raw string runs,
    /// and a trailing `/` makes `rm` and `find` follow a symlink.
    NotCanonical,
    /// The path holds shell syntax, such as `;`, `|` or `$(`. Only a move's
    /// target folder is refused for this; a remove path that holds it fails
    /// the shell rule as [`PlanError::ShellString`].
    ShellSyntax,
}

/// Why the context in [`PlanError::InvalidScanContext`] is unusable. Each
/// one would silently switch off a remove-path refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanContextError {
    /// The home directory is empty or relative.
    HomeNotAbsolute,
    /// The home directory is `/`.
    HomeIsRoot,
    /// The home directory has a `..` component.
    HomeHasParentComponent,
    /// The mount list is empty; it always holds at least `/`.
    NoMountPoints,
    /// A mount point is not absolute.
    MountPointNotAbsolute,
}

/// Why [`Plan::from_selection`] refused a selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    /// The Scan's home or mount list is unusable, so no selection is checked.
    InvalidScanContext(ScanContextError),
    /// No Item is selected.
    EmptySelection,
    /// A selected id names no Item of the Scan.
    UnknownItem(ItemId),
    /// An Item's path is not valid UTF-8, so it cannot be shown exactly.
    NonUtf8ItemPath(ItemId),
    /// A selected Item cannot be selected, such as one whose tool is missing.
    Unavailable {
        /// The Item.
        item: ItemId,
    },
    /// An Item's command is an empty argv.
    EmptyArgv {
        /// The Item.
        item: ItemId,
    },
    /// An Item's argv runs a shell, a command wrapper or a shell string.
    ShellString {
        /// The Item.
        item: ItemId,
        /// The refused argv.
        argv: Vec<String>,
    },
    /// A user-level Item's argv matches no row of the allowlist of programs
    /// and leading arguments a Plan may run.
    UnlistedProgram {
        /// The Item.
        item: ItemId,
        /// The refused argv.
        argv: Vec<String>,
    },
    /// An Item would remove a path that must never be removed.
    UnsafeRemovePath {
        /// The Item.
        item: ItemId,
        /// The refused path.
        path: String,
        /// Why it was refused.
        reason: UnsafePath,
    },
    /// An Item's `find` lacks `-xdev`, so it could delete into a filesystem
    /// mounted below a path. The allowlist rows pin `-xdev` and
    /// `--one-file-system` first, so this is defence in depth (D66).
    CrossesFilesystems {
        /// The Item.
        item: ItemId,
        /// The refused argv.
        argv: Vec<String>,
    },
    /// An Item's privileged op failed [`PrivilegedOp::validate`].
    InvalidOp {
        /// The Item.
        item: ItemId,
        /// Why the op failed.
        error: OpError,
    },
    /// Two user-level Steps run the same command: two Items that never
    /// merge, or Items in different Categories. The second run would free
    /// nothing and its bytes would be counted twice (D54, D69).
    DuplicateCommand {
        /// The lead Item of the first Step, the lower id.
        first: ItemId,
        /// The lead Item of the second Step, the higher id.
        second: ItemId,
    },
    /// One user-level Step removes a tree that another Step's tree equals
    /// or holds, so the inner tree would be counted twice and its Step would
    /// run on a tree already gone (D69).
    OverlappingRemoval {
        /// The lead Item of the Step whose tree holds the other.
        outer: ItemId,
        /// The lead Item of the Step whose tree lies inside it.
        inner: ItemId,
    },
    /// A Step does not remove an Item it covers: with several Items, the
    /// Item's path lies under none of the trees the Step's command removes
    /// (D68); with one, its command names a toolchain version or a libvirt
    /// volume that is not, or may not be, the Item's path.
    ItemOutsideStep {
        /// The Item the Step would claim but not remove.
        item: ItemId,
        /// The Step's display.
        step_display: String,
    },
    /// A move was asked for an Item that is not a VM image or a large file,
    /// the only Items a Move Step may copy and remove (D261).
    MoveNotAllowed {
        /// The Item.
        id: ItemId,
    },
    /// A move's target folder cannot be shown exactly or would run as shell
    /// syntax. Checked lexically; the Run's preflight resolves it (D265).
    UnsafeMoveTarget {
        /// The Item.
        id: ItemId,
        /// Why the folder was refused.
        reason: UnsafePath,
    },
    /// A move's destination is its source, or lies inside it.
    MoveOntoSource {
        /// The Item.
        id: ItemId,
    },
    /// An Item is both selected for removal and asked to be moved, so one
    /// of the two would act on a file already gone.
    MovedAndRemoved {
        /// The Item.
        id: ItemId,
    },
    /// Two moves would write the same destination; the second copy would
    /// find the first's file there (D267).
    DuplicateMoveDestination {
        /// The destination both moves name.
        destination: PathBuf,
    },
    /// The Plan is not the one the user reviewed.
    FingerprintMismatch {
        /// The fingerprint of the Plan the user reviewed.
        reviewed: Fingerprint,
        /// The fingerprint of this Plan.
        actual: Fingerprint,
    },
}

impl fmt::Display for UnsafePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Root => write!(f, "it is the root directory"),
            Self::Home => write!(f, "it is the home directory"),
            Self::HomeAncestor => write!(f, "it holds the home directory"),
            Self::MountRoot => write!(f, "it is a mount point"),
            Self::HoldsMountPoint => write!(f, "it holds a mount point"),
            Self::Relative => write!(f, "it is not absolute"),
            Self::ParentComponent => write!(f, "it has a `..` component"),
            Self::NonUtf8 => write!(f, "it is not valid UTF-8"),
            Self::MissingOperand => {
                write!(f, "no path is named, so the working directory would be")
            }
            Self::NotCanonical => write!(f, "it is not written in canonical form"),
            Self::ShellSyntax => write!(f, "it holds shell syntax"),
        }
    }
}

impl fmt::Display for ScanContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HomeNotAbsolute => write!(f, "the home directory is not absolute"),
            Self::HomeIsRoot => write!(f, "the home directory is the root directory"),
            Self::HomeHasParentComponent => {
                write!(f, "the home directory has a `..` component")
            }
            Self::NoMountPoints => write!(f, "no mount point is listed"),
            Self::MountPointNotAbsolute => write!(f, "a mount point is not absolute"),
        }
    }
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidScanContext(error) => {
                write!(f, "the Scan cannot be planned against: {error}")
            }
            Self::EmptySelection => write!(f, "no Item is selected"),
            Self::UnknownItem(id) => write!(f, "Item {} is not in this Scan", id.0),
            Self::NonUtf8ItemPath(id) => write!(f, "Item {} has a path that is not UTF-8", id.0),
            Self::Unavailable { item } => write!(f, "Item {} cannot be selected", item.0),
            Self::EmptyArgv { item } => write!(f, "Item {} has an empty command", item.0),
            Self::ShellString { item, argv } => {
                write!(
                    f,
                    "Item {} runs a shell or a shell string: {argv:?}",
                    item.0
                )
            }
            Self::UnlistedProgram { item, argv } => {
                write!(
                    f,
                    "Item {} runs a program Leteo does not plan: {argv:?}",
                    item.0
                )
            }
            Self::UnsafeRemovePath { item, path, reason } => {
                write!(f, "Item {} would remove {path:?}: {reason}", item.0)
            }
            Self::CrossesFilesystems { item, argv } => {
                write!(
                    f,
                    "Item {} could remove across filesystems: {argv:?}",
                    item.0
                )
            }
            Self::InvalidOp { item, error } => {
                write!(f, "Item {} has an invalid op: {error}", item.0)
            }
            Self::DuplicateCommand { first, second } => {
                write!(f, "Items {} and {} run the same command", first.0, second.0)
            }
            Self::OverlappingRemoval { outer, inner } => {
                write!(
                    f,
                    "Item {} removes a tree that holds what Item {} removes",
                    outer.0, inner.0
                )
            }
            Self::ItemOutsideStep { item, step_display } => {
                write!(
                    f,
                    "Item {} is not removed by its Step: {step_display}",
                    item.0
                )
            }
            Self::MoveNotAllowed { id } => {
                write!(
                    f,
                    "Item {} cannot be moved: only a VM image or a large file can",
                    id.0
                )
            }
            Self::UnsafeMoveTarget { id, reason } => {
                write!(
                    f,
                    "Item {} cannot be moved into that folder: {reason}",
                    id.0
                )
            }
            Self::MoveOntoSource { id } => {
                write!(f, "Item {} would be moved onto itself or into itself", id.0)
            }
            Self::MovedAndRemoved { id } => {
                write!(
                    f,
                    "Item {} is both selected for removal and to be moved",
                    id.0
                )
            }
            Self::DuplicateMoveDestination { destination } => {
                write!(f, "two moves would write to {destination:?}")
            }
            Self::FingerprintMismatch { reviewed, actual } => {
                write!(
                    f,
                    "the Plan changed since it was reviewed: {reviewed} became {actual}"
                )
            }
        }
    }
}

impl std::error::Error for PlanError {}

impl Plan {
    /// Builds the Plan that removes the `selected` Items of `scan` and moves
    /// the Items named in `moves`.
    ///
    /// The Scan's home and mount list are checked first, before the
    /// selection is read: an unusable one refuses every selection.
    ///
    /// The selection is a set: order and repeats do not matter. Items with
    /// the same Category and the same [`CleanMethod::commands`] share one
    /// Step, except that a `rm`, `find`, `cargo`, `virsh` or `git` command never merges.
    /// `SnapperDelete` Items of one Category and config share one Step that
    /// deletes every snapshot they name, ascending and once each.
    /// User-level Steps come first, then gated ones; each group is sorted by
    /// Category, then largest first. Refuses the whole selection if any Item
    /// fails a check; the first failure in id order wins. A merged Step must
    /// remove every covered Item's path, and no two user-level Steps may run
    /// the same command or remove nested trees, or the selection is refused
    /// too.
    ///
    /// Each of `moves` adds one [`StepKind::Move`] Step, in request order
    /// before ordering; pass `&[]` for a Plan with no move.
    ///
    /// Either `selected` or `moves` may be empty, not both. A move is
    /// refused unless its Item exists, has a UTF-8 path, can be selected and
    /// was found by the `vm-image` or `large-file` detector
    /// ([`PlanError::MoveNotAllowed`]). Its source passes the same
    /// remove-path refusals as an `rm` operand, since the Step's last argv
    /// removes it. Its target folder must be absolute, UTF-8, canonical and
    /// free of shell syntax ([`PlanError::UnsafeMoveTarget`]), and its
    /// destination must not be or lie inside its source
    /// ([`PlanError::MoveOntoSource`]); every argv passes the shell rule. An
    /// Item may not be both selected and moved
    /// ([`PlanError::MovedAndRemoved`]), and no two moves may share a
    /// destination ([`PlanError::DuplicateMoveDestination`]). These checks
    /// are lexical; the Run's preflight resolves the paths. A Move Step never
    /// merges with another Step. Every selected Item is checked before any
    /// move; moves are checked in request order.
    pub fn from_selection(
        scan: &ScanResult,
        selected: &[ItemId],
        moves: &[MoveRequest],
    ) -> Result<Self, PlanError> {
        check_scan_context(scan)?;
        let ids: BTreeSet<ItemId> = selected.iter().copied().collect();
        if ids.is_empty() && moves.is_empty() {
            return Err(PlanError::EmptySelection);
        }
        let items = ids
            .iter()
            .map(|&id| {
                scan.item(id)
                    .map(|item| (id, item))
                    .ok_or(PlanError::UnknownItem(id))
            })
            .collect::<Result<Vec<_>, _>>()?;
        for &(id, item) in &items {
            validate(scan, id, item)?;
        }
        let groups = group(&items);
        for group in &groups {
            check_merged_step(group)?;
        }
        check_user_steps(&groups)?;
        let mut steps = Vec::new();
        for group in groups {
            if let Some(&(id, lead)) = group.first() {
                steps.push(build_step(id, lead, &group, scan.home())?);
            }
        }
        let mut destinations = BTreeSet::new();
        for request in moves {
            if ids.contains(&request.item) {
                return Err(PlanError::MovedAndRemoved { id: request.item });
            }
            let step = build_move_step(scan, request)?;
            check_move_survives(&step, request.item, &steps)?;
            if let StepKind::Move { destination, .. } = &step.kind {
                if !destinations.insert(destination.clone()) {
                    return Err(PlanError::DuplicateMoveDestination {
                        destination: destination.clone(),
                    });
                }
            }
            steps.push(step);
        }
        let steps = order(steps);
        let fingerprint = fingerprint(&steps);
        Ok(Self { steps, fingerprint })
    }

    /// The Steps, in the order they run.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// The digest of the ordered Steps the user reviews.
    pub fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }

    /// Whether this Plan is the one the user reviewed: `Ok` only when
    /// `reviewed` equals [`Plan::fingerprint`].
    pub fn check_fingerprint(&self, reviewed: Fingerprint) -> Result<(), PlanError> {
        if reviewed == self.fingerprint {
            Ok(())
        } else {
            Err(PlanError::FingerprintMismatch {
                reviewed,
                actual: self.fingerprint,
            })
        }
    }

    /// One line per Step, in order: `"{id}. {display}"`, or
    /// `"{id}. [gate] {display}"` for a gated Step. A Move Step's display
    /// lines are joined by ` && `, as they run: each only after the one
    /// before it succeeds. Renders only; checks nothing.
    pub fn dry_run(&self) -> Vec<String> {
        self.steps
            .iter()
            .map(|step| match &step.kind {
                StepKind::UserCommand { .. } | StepKind::UserCommands { .. } => {
                    format!("{}. {}", step.id.0, step.display)
                }
                StepKind::Privileged { .. } => format!("{}. [gate] {}", step.id.0, step.display),
                StepKind::Move { .. } => {
                    format!("{}. {}", step.id.0, step.display.replace('\n', " && "))
                }
            })
            .collect()
    }
}

/// Refuses a Scan whose home or mount list would switch off a remove-path
/// refusal: home must be absolute, not `/` and free of `..`, and every mount
/// point, of which there is at least one, must be absolute.
fn check_scan_context(scan: &ScanResult) -> Result<(), PlanError> {
    let home = scan.home();
    let error = if !home.is_absolute() {
        Some(ScanContextError::HomeNotAbsolute)
    } else if home == Path::new("/") {
        Some(ScanContextError::HomeIsRoot)
    } else if home.components().any(|c| c == Component::ParentDir) {
        Some(ScanContextError::HomeHasParentComponent)
    } else if scan.mount_points().is_empty() {
        Some(ScanContextError::NoMountPoints)
    } else if scan.mount_points().iter().any(|mount| !mount.is_absolute()) {
        Some(ScanContextError::MountPointNotAbsolute)
    } else {
        None
    };
    error.map_or(Ok(()), |error| Err(PlanError::InvalidScanContext(error)))
}

/// The per-Item checks of [`Plan::from_selection`], in order.
fn validate(scan: &ScanResult, id: ItemId, item: &Item) -> Result<(), PlanError> {
    if item.path.to_str().is_none() {
        return Err(PlanError::NonUtf8ItemPath(id));
    }
    if item.unavailable.is_some() {
        return Err(PlanError::Unavailable { item: id });
    }
    if let CleanMethod::Privileged { op } = &item.clean {
        op.validate()
            .map_err(|error| PlanError::InvalidOp { item: id, error })?;
    }
    let privileged = matches!(item.clean, CleanMethod::Privileged { .. });
    for argv in item.clean.commands() {
        check_shell_rule(id, &argv)?;
        if !privileged && !is_listed(&argv) {
            return Err(PlanError::UnlistedProgram { item: id, argv });
        }
    }
    check_remove_paths(scan, id, &item.clean)?;
    check_named_removal(scan, id, item)
}

/// Characters that never belong in a program name: one of them means a
/// command line was squeezed into argv[0].
const PROGRAM_SHELL_CHARS: &str = ";|&<>$`(){}*?!~#'\"";

/// Programs that run a command line rather than a command.
const SHELLS: &[&str] = &[
    "sh", "bash", "dash", "zsh", "fish", "ksh", "mksh", "csh", "tcsh", "busybox",
];

/// Programs that run another argv, which would then escape these checks.
const WRAPPERS: &[&str] = &[
    "env",
    "xargs",
    "sudo",
    "doas",
    "su",
    "runuser",
    "pkexec",
    "nohup",
    "nice",
    "ionice",
    "timeout",
    "setsid",
    "stdbuf",
    "chroot",
    "flock",
    "watch",
    "script",
    "systemd-run",
    "nsenter",
    "unshare",
    "flatpak-spawn",
    "bwrap",
    "setpriv",
    "chrt",
    "taskset",
];

/// Interpreters, which run code given inline or from a file.
const INTERPRETERS: &[&str] = &[
    "python", "python3", "perl", "node", "ruby", "php", "lua", "awk", "gawk", "mawk", "nawk",
    "tclsh",
];

/// What may follow the leading arguments of a [`USER_PROGRAMS`] row.
enum Tail {
    /// One or more operands, each path-checked by [`check_remove_paths`].
    Operands,
    /// One or more `find` starting points, each path-checked by
    /// [`check_remove_paths`], then exactly these arguments. No starting
    /// point may read as an option or an operator.
    StartPointsThen(&'static [&'static str]),
    /// Nothing at all.
    Empty,
    /// Only `allowed` flags, each at most once, as `--flag <v>` or
    /// `--flag=<v>`; every `required` flag must be among them.
    Flags {
        allowed: &'static [&'static str],
        required: &'static [&'static str],
    },
    /// Exactly `<main> worktree remove -- <path>`, after `git -C`: both paths
    /// absolute, canonical and free of `..`, and `<main>` not inside
    /// `<path>`. No `--force` fits, so git keeps its own refusals.
    WorktreeRemove,
    /// Exactly this many operands, none empty or starting with `-`.
    /// [`check_named_removal`] then holds them to the Item's own path.
    Names(usize),
    /// Exactly one `<tool>@<version>`, with one `@` and neither side empty,
    /// not starting with `-`. [`check_named_removal`] as for `Names`.
    ToolAtVersion,
}

/// The leading arguments every `chmod` must start with: recursive, owner
/// write only, then the end of options, so every argument after them is an
/// operand.
const CHMOD_PREFIX: &[&str] = &["-R", "u+w", "--"];

/// The leading arguments every `rm` must start with: recursive, forced,
/// bounded to one filesystem, then the end of options. Everything after them
/// is an operand, so none can hide before the `--` (D65).
const RM_PREFIX: &[&str] = &["-rf", "--one-file-system", "--"];

/// The arguments every `find` must end with: bounded to one filesystem,
/// sparing the starting points, deleting. Nothing else may appear, so no
/// `find` follows a symlink or writes a file (D66).
const FIND_SUFFIX: &[&str] = &["-xdev", "-mindepth", "1", "-delete"];

/// The closed allowlist for user-level argvs: a program, the leading
/// arguments it must start with and the shape of the rest, so a trailing
/// flag cannot move or widen the removed tree past the path check (D64).
/// `uv`, `pip`, `npm`, `pnpm` and `yarn` must pin the tree they remove;
/// `go clean`, `dotnet nuget locals global-packages --clear`, `ccache -C`,
/// `gem cleanup`, `composer clear-cache` and `dart pub cache clean` name no
/// tree and pass only as a `ToolCommandAt` (D280, D281, D282);
/// `bun pm cache rm` names no tree and takes nothing after it, nor does `flatpak
/// uninstall --user --unused -y` (D221), `conda clean --all -y` or a `podman …
/// prune`. A `rustup`, `mise`, `asdf` or `pyenv` uninstall names a version and
/// passes only as a `ToolCommandAt` at exactly that version's directory, and a
/// `virsh … vol-delete` names one path. `conda env
/// remove -y` must pin the environment by `--prefix`, never by a `-n` name
/// another conda root could resolve (D278). `cargo` must pin its build dir with
/// `--config`, to its `--target-dir` (D93, D194).
/// Privileged argvs are closed by [`PrivilegedOp`] instead. A detector that
/// adds a new tool command adds its row here.
const USER_PROGRAMS: &[(&str, &[&str], Tail)] = &[
    ("rm", RM_PREFIX, Tail::Operands),
    ("find", &[], Tail::StartPointsThen(FIND_SUFFIX)),
    ("gio", &["trash", "--empty"], Tail::Empty),
    (
        "cargo",
        &["clean"],
        Tail::Flags {
            allowed: &["--manifest-path", "--target-dir", "--config"],
            required: &["--manifest-path", "--config"],
        },
    ),
    (
        "uv",
        &["cache", "clean"],
        Tail::Flags {
            allowed: &["--cache-dir"],
            required: &["--cache-dir"],
        },
    ),
    (
        "pip",
        &["cache", "purge"],
        Tail::Flags {
            allowed: &["--cache-dir"],
            required: &["--cache-dir"],
        },
    ),
    (
        "npm",
        &["cache", "clean", "--force"],
        Tail::Flags {
            allowed: &["--cache"],
            required: &["--cache"],
        },
    ),
    (
        "pnpm",
        &["store", "prune"],
        Tail::Flags {
            allowed: &["--store-dir"],
            required: &["--store-dir"],
        },
    ),
    (
        "yarn",
        &["cache", "clean"],
        Tail::Flags {
            allowed: &["--cache-folder"],
            required: &["--cache-folder"],
        },
    ),
    // An agent worktree's removal, never forced: git itself refuses a dirty
    // or locked one, and keeps its branch (D315).
    ("git", &["-C"], Tail::WorktreeRemove),
    ("bun", &["pm", "cache", "rm"], Tail::Empty),
    ("conda", &["clean", "--all", "-y"], Tail::Empty),
    (
        "conda",
        &["env", "remove", "-y"],
        Tail::Flags {
            allowed: &["--prefix"],
            required: &["--prefix"],
        },
    ),
    // `go clean` takes no path: the go detectors emit it only as a
    // `ToolCommandAt`, whose probe-reported path is checked instead (D280).
    ("go", &["clean", "-cache"], Tail::Empty),
    ("go", &["clean", "-modcache"], Tail::Empty),
    // Like `go clean`, these take no path and pass only as a `ToolCommandAt`
    // (D282). `global-packages`, never `all`: `all` also clears NuGet's HTTP,
    // temp and plugins caches, which the Item never shows.
    (
        "dotnet",
        &["nuget", "locals", "global-packages", "--clear"],
        Tail::Empty,
    ),
    ("ccache", &["-C"], Tail::Empty),
    // Nor do these: each acts on the directory its tool's own environment
    // or config names, so the ruby, composer and dart detectors emit them
    // only as a `ToolCommandAt` at a probe-reported path (D281).
    ("gem", &["cleanup", "--user-install"], Tail::Empty),
    ("composer", &["clear-cache"], Tail::Empty),
    ("dart", &["pub", "cache", "clean", "-f"], Tail::Empty),
    // The first half of `RemoveReadOnlyTree`: Go writes its module cache
    // read-only, so `rm` alone fails partway (D280).
    ("chmod", CHMOD_PREFIX, Tail::Operands),
    // The docker prunes, each exactly as the docker detector emits it, so no
    // flag can widen one (D106), and each pinned to the rootful daemon's
    // socket, so none follows DOCKER_HOST or a context elsewhere (D107).
    (
        "docker",
        &["--host", DOCKER_SOCKET, "builder", "prune", "-f"],
        Tail::Empty,
    ),
    (
        "docker",
        &["--host", DOCKER_SOCKET, "image", "prune", "-f"],
        Tail::Empty,
    ),
    (
        "docker",
        &["--host", DOCKER_SOCKET, "image", "prune", "-a", "-f"],
        Tail::Empty,
    ),
    (
        "docker",
        &["--host", DOCKER_SOCKET, "container", "prune", "-f"],
        Tail::Empty,
    ),
    (
        "docker",
        &["--host", DOCKER_SOCKET, "volume", "prune", "-f"],
        Tail::Empty,
    ),
    // The user installation's unused Flatpak runtimes, exactly as the
    // flatpak-user detector emits it, so no flag such as `--delete-data` or
    // another installation can widen it (D221).
    (
        "flatpak",
        &["uninstall", "--user", "--unused", "-y"],
        Tail::Empty,
    ),
    // The toolchain uninstalls name a version, not a tree, and pass only as a
    // `ToolCommandAt` at the one directory that name can mean; see
    // `uninstalls_exactly`.
    ("rustup", &["toolchain", "uninstall"], Tail::Names(1)),
    ("mise", &["uninstall"], Tail::ToolAtVersion),
    ("asdf", &["uninstall"], Tail::Names(2)),
    ("pyenv", &["uninstall", "-f"], Tail::Names(1)),
    // The rootless podman prunes, each exactly as the podman detector emits
    // it, so no flag such as `--external`, `--url` or `--root` can widen or
    // move one. The Run removes the variables that would point podman at a
    // remote or at another storage.
    ("podman", &["image", "prune", "-f"], Tail::Empty),
    ("podman", &["image", "prune", "-a", "-f"], Tail::Empty),
    ("podman", &["container", "prune", "-f"], Tail::Empty),
    ("podman", &["volume", "prune", "-f"], Tail::Empty),
    // One volume of the user's own libvirt session, named by its path. The
    // system connection is root's and is never run.
    ("virsh", VIRSH_VOL_DELETE, Tail::Names(1)),
];

/// The leading arguments of the only `virsh` a Plan runs.
const VIRSH_VOL_DELETE: &[&str] = &["--connect", "qemu:///session", "vol-delete"];

/// The only daemon a docker prune may target: the rootful one, whose data
/// root is `/var/lib/docker` (D107).
const DOCKER_SOCKET: &str = "unix:///var/run/docker.sock";

/// The `find` actions that run another program. The find row already
/// refuses them; the shell rule keeps them as defence in depth, since it runs
/// before the allowlist and on privileged argvs too (D66).
const FIND_EXEC_ACTIONS: &[&str] = &["-exec", "-execdir", "-ok", "-okdir"];

/// Shell syntax that has no business in an argument of an argv run without
/// a shell.
const SHELL_SUBSTRINGS: &[&str] = &["$(", "`", "${", "&&", "||", ";", "|", ">", "<"];

/// The shell rule: refuses an empty argv, and one that runs a shell, a
/// command wrapper, an interpreter, a `find` that runs programs, or holds
/// shell syntax.
fn check_shell_rule(id: ItemId, argv: &[String]) -> Result<(), PlanError> {
    let Some((program, args)) = argv.split_first() else {
        return Err(PlanError::EmptyArgv { item: id });
    };
    let name = basename(program);
    let refused = program
        .chars()
        .any(|c| c.is_whitespace() || PROGRAM_SHELL_CHARS.contains(c))
        || SHELLS.contains(&name)
        || WRAPPERS.contains(&name)
        || INTERPRETERS.contains(&name)
        || (name == "find" && args.iter().any(|a| FIND_EXEC_ACTIONS.contains(&a.as_str())))
        || args.iter().any(|a| has_shell_syntax(a));
    if refused {
        return Err(PlanError::ShellString {
            item: id,
            argv: argv.to_vec(),
        });
    }
    Ok(())
}

/// Whether `arg` holds one of [`SHELL_SUBSTRINGS`].
fn has_shell_syntax(arg: &str) -> bool {
    SHELL_SUBSTRINGS.iter().any(|s| arg.contains(s))
}

/// Whether `argv` matches a row of [`USER_PROGRAMS`]: its program is the
/// bare name or `/usr/bin/<name>`, its arguments start with the row's, and
/// the rest fits the row's [`Tail`]. Any other path to the program, such as
/// `~/.local/bin/rm`, does not match. A `cargo` must also pass
/// [`build_dir_pinned`].
fn is_listed(argv: &[String]) -> bool {
    let Some((program, args)) = argv.split_first() else {
        return false;
    };
    USER_PROGRAMS.iter().any(|(name, prefix, tail)| {
        (program == name || program.strip_prefix("/usr/bin/") == Some(name))
            && args.len() >= prefix.len()
            && args.iter().zip(*prefix).all(|(arg, want)| arg == want)
            && tail_fits(tail, &args[prefix.len()..])
            && (*name != "cargo" || build_dir_pinned(args))
    })
}

/// Whether a `cargo` argv's `--config` pins `build.build-dir` to its
/// `--target-dir`, written exactly as [`cargo_build_dir_config`] writes it.
/// `cargo clean` removes the build dir too, so another key, another path or
/// a config file could remove a tree nobody was shown (D93, D194). A
/// `--config` left without its value is refused. With no single
/// `--target-dir` there is nothing to compare, and the remove-path rule
/// refuses the argv as `MissingOperand`.
fn build_dir_pinned(args: &[String]) -> bool {
    let Some(configs) = flag_values(args, "--config") else {
        return false;
    };
    match flag_values(args, "--target-dir").as_deref() {
        Some([target]) => configs
            .iter()
            .all(|config| *config == cargo_build_dir_config(target)),
        _ => true,
    }
}

/// Whether `rest`, the arguments after a row's leading ones, fits `tail`.
/// A flag takes the next argument as its value without looking at it. Only a
/// trailing flag, left with no value, fits and reaches the remove-path rule
/// as `MissingOperand`. A flag whose value is another flag swallows it; when
/// the swallowed flag's own value follows, that value fits no flag and the
/// argv is refused as `UnlistedProgram`.
fn tail_fits(tail: &Tail, rest: &[String]) -> bool {
    let (allowed, required) = match tail {
        Tail::Operands => return !rest.is_empty(),
        Tail::StartPointsThen(suffix) => {
            let Some(split) = rest.len().checked_sub(suffix.len()) else {
                return false;
            };
            let (starts, end) = rest.split_at(split);
            return !starts.is_empty()
                && starts.iter().all(|a| is_find_start_point(a))
                && end.iter().zip(*suffix).all(|(arg, want)| arg == want);
        }
        Tail::Empty => return rest.is_empty(),
        Tail::WorktreeRemove => return worktree_removed(rest).is_some(),
        Tail::Names(count) => {
            return rest.len() == *count && rest.iter().all(|name| is_name(name));
        }
        Tail::ToolAtVersion => {
            let [spec] = rest else {
                return false;
            };
            return spec.split_once('@').is_some_and(|(tool, version)| {
                is_name(tool) && is_name(version) && !version.contains('@')
            });
        }
        Tail::Flags { allowed, required } => (allowed, required),
    };
    let mut seen: Vec<&str> = Vec::new();
    let mut rest = rest.iter();
    while let Some(arg) = rest.next() {
        let Some(&flag) = allowed.iter().find(|&&flag| {
            arg == flag || arg.strip_prefix(flag).is_some_and(|v| v.starts_with('='))
        }) else {
            return false;
        };
        if seen.contains(&flag) {
            return false;
        }
        seen.push(flag);
        if arg == flag {
            rest.next();
        }
    }
    required.iter().all(|flag| seen.contains(flag))
}

/// The worktree that `rest`, what follows `git -C`, removes: `rest` is
/// exactly `<main> worktree remove -- <path>`, as [`Tail::WorktreeRemove`]
/// describes. `None` for anything else.
fn worktree_removed(rest: &[String]) -> Option<&str> {
    let [main, worktree, remove, end, path] = rest else {
        return None;
    };
    let exact = |p: &str| lexical_reason(Path::new(p)).is_none() && is_canonical(p);
    (worktree == "worktree"
        && remove == "remove"
        && end == "--"
        && exact(main)
        && exact(path)
        && !Path::new(main).starts_with(path))
    .then_some(path.as_str())
}

/// Whether `name` is an operand a program cannot read as an option.
fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-')
}

/// The remove-path rule, for user-level Items only. The removed paths are
/// the ones [`removed_trees`] reads. It refuses a `rm`, `find` or
/// `cargo clean` that names no such path, a flag left without its value,
/// and a removed path that is relative, has a `..`, or is `/`, home, an
/// ancestor of home or a mount point. A `cargo` `--manifest-path` is not
/// removed, so it must only be absolute and hold no `..`. A `uv` or `pip`
/// must name its `--cache-dir`, a `npm` its `--cache`, a `pnpm` its
/// `--store-dir`, a `yarn` its `--cache-folder` and a `conda env remove` its
/// `--prefix`: without one, the tool takes the tree from
/// config files and the environment, which the Plan does not pin (D67). The
/// other listed argvs, `gio trash --empty`, `bun pm cache rm`, the five
/// `docker --host … prune` (D106, D107), `flatpak uninstall --user
/// --unused -y` (D221), `conda clean --all -y` (D278) and the four
/// `podman … prune`, take no operand and pass.
/// A `rm` always has `--one-file-system` and a `find` always has `-xdev`,
/// since [`RM_PREFIX`] and [`FIND_SUFFIX`] pin them; [`check_one_filesystem`]
/// still checks `find` once every path passes.
fn check_remove_paths(scan: &ScanResult, id: ItemId, clean: &CleanMethod) -> Result<(), PlanError> {
    let refuse = |path: &str, reason| PlanError::UnsafeRemovePath {
        item: id,
        path: path.to_string(),
        reason,
    };
    if let CleanMethod::ToolCommand { argv } = clean {
        if let Some((program, args)) = argv.split_first() {
            if basename(program) == "cargo" {
                let manifests = flag_values(args, "--manifest-path")
                    .ok_or_else(|| refuse("", UnsafePath::MissingOperand))?;
                for manifest in manifests {
                    if let Some(reason) = lexical_reason(Path::new(manifest)) {
                        return Err(refuse(manifest, reason));
                    }
                }
            }
        }
    }
    let operands = match removed_trees(clean) {
        Ok(Some(operands)) => operands,
        Ok(None) => return Ok(()),
        Err(reason) => {
            let path = match clean {
                CleanMethod::RemoveTree { path }
                | CleanMethod::RemoveReadOnlyTree { path }
                | CleanMethod::ToolCommandAt { path, .. } => path.to_string_lossy().into_owned(),
                _ => String::new(),
            };
            return Err(refuse(&path, reason));
        }
    };
    for operand in operands {
        if let Some(reason) = unsafe_reason(scan, operand) {
            return Err(refuse(operand, reason));
        }
    }
    if let CleanMethod::ToolCommand { argv } = clean {
        check_one_filesystem(id, argv)?;
    }
    Ok(())
}

/// The trees a user-level command removes: the path of a `RemoveTree`, a
/// `RemoveReadOnlyTree` or a `ToolCommandAt` (with its argv's own trees,
/// unless [`is_treeless`] says it names none), the volume of `virsh
/// vol-delete`, the operands of `rm` and `chmod`, the starting points of `find`, the `--target-dir` of
/// `cargo clean`, the `--cache-dir` of `uv` and `pip`, the `--cache` of
/// `npm`, the `--store-dir` of `pnpm`, the `--cache-folder` of `yarn` and the
/// `--prefix` of `conda env remove`. `Ok(None)`
/// when the command names no tree — a Privileged op, an empty argv, or any
/// other program or `conda` subcommand, of which only `gio trash --empty`,
/// `bun pm cache rm`, the `docker … prune`s, `flatpak uninstall --user
/// --unused -y`, `conda clean --all -y` and the `podman … prune`s are listed.
/// `Err` for a `RemoveTree`,
/// `RemoveReadOnlyTree` or `ToolCommandAt` path that is not UTF-8
/// (`NonUtf8`), for a `rm`, `chmod`, `find`, `cargo`, `uv`, `pip`, `npm`,
/// `pnpm`, `yarn` or `conda env` that names no tree or leaves a flag without
/// its value (`MissingOperand`), for a `rm` or `chmod` that does not start with
/// [`RM_PREFIX`] or [`CHMOD_PREFIX`] or a `virsh` without
/// [`VIRSH_VOL_DELETE`] (`MissingOperand`), and for a bare argv
/// of a program [`is_treeless`] names, which names no tree: only a
/// `ToolCommandAt` pins it (`MissingOperand`).
fn removed_trees(clean: &CleanMethod) -> Result<Option<Vec<&str>>, UnsafePath> {
    match clean {
        CleanMethod::RemoveTree { path } | CleanMethod::RemoveReadOnlyTree { path } => path
            .to_str()
            .map(|path| Some(vec![path]))
            .ok_or(UnsafePath::NonUtf8),
        CleanMethod::ToolCommandAt { argv, path } => {
            let mut trees = vec![path.to_str().ok_or(UnsafePath::NonUtf8)?];
            // A tree-less program names no tree; any other program's own
            // trees are checked too, so the path beside it cannot hide what
            // it removes.
            if !argv.first().is_some_and(|program| is_treeless(program)) {
                trees.extend(command_trees(argv)?.unwrap_or_default());
            }
            Ok(Some(trees))
        }
        CleanMethod::ToolCommand { argv } => command_trees(argv),
        CleanMethod::Privileged { .. } | CleanMethod::InSteam { .. } => Ok(None),
    }
}

/// The [`USER_PROGRAMS`] whose argv names no tree: each removes the
/// directory its own environment or config picks, so it plans only as a
/// `ToolCommandAt`, whose probe-reported path is checked instead (D280, D281,
/// D282).
const TREELESS_PROGRAMS: &[&str] = &["go", "dotnet", "ccache", "gem", "composer", "dart"];

/// Whether `program`'s argv names no tree: one of the [`TREELESS_PROGRAMS`],
/// or of the [`TOOLCHAIN_MANAGERS`], whose argv names a version instead.
fn is_treeless(program: &str) -> bool {
    let name = basename(program);
    TREELESS_PROGRAMS.contains(&name) || TOOLCHAIN_MANAGERS.contains(&name)
}

/// [`removed_trees`] of one user-level argv.
fn command_trees(argv: &[String]) -> Result<Option<Vec<&str>>, UnsafePath> {
    let Some((program, args)) = argv.split_first() else {
        return Ok(None);
    };
    let trees = match basename(program) {
        "rm" => operands_after(args, RM_PREFIX).ok_or(UnsafePath::MissingOperand)?,
        "chmod" => operands_after(args, CHMOD_PREFIX).ok_or(UnsafePath::MissingOperand)?,
        name if is_treeless(name) => return Err(UnsafePath::MissingOperand),
        "virsh" => operands_after(args, VIRSH_VOL_DELETE).ok_or(UnsafePath::MissingOperand)?,
        "find" => find_start_points(args),
        "git" => args
            .split_first()
            .filter(|(flag, _)| *flag == "-C")
            .and_then(|(_, rest)| worktree_removed(rest))
            .map(|path| vec![path])
            .ok_or(UnsafePath::MissingOperand)?,
        "cargo" => flag_values(args, "--target-dir").ok_or(UnsafePath::MissingOperand)?,
        "uv" | "pip" => flag_values(args, "--cache-dir").ok_or(UnsafePath::MissingOperand)?,
        // npm clears only `<cache>/_cacache`, but the whole `--cache` dir is
        // reported: safe for the overlap check, though it would refuse a
        // future Item under `~/.npm/_npx` or `~/.npm/_logs` beside the npm one.
        "npm" => flag_values(args, "--cache").ok_or(UnsafePath::MissingOperand)?,
        "pnpm" => flag_values(args, "--store-dir").ok_or(UnsafePath::MissingOperand)?,
        "yarn" => flag_values(args, "--cache-folder").ok_or(UnsafePath::MissingOperand)?,
        "conda" if args.first().map(String::as_str) == Some("env") => {
            flag_values(args, "--prefix").ok_or(UnsafePath::MissingOperand)?
        }
        _ => return Ok(None),
    };
    if trees.is_empty() {
        Err(UnsafePath::MissingOperand)
    } else {
        Ok(Some(trees))
    }
}

/// Refuses, as [`PlanError::ItemOutsideStep`], an Item whose command names what
/// it removes in the tool's own terms and could mean something else than the
/// Item's path: one of the [`TOOLCHAIN_MANAGERS`] unless
/// [`uninstalls_exactly`] says it removes that path and no other, and a
/// `virsh vol-delete` or `git worktree remove` of another path. Any other command passes.
fn check_named_removal(scan: &ScanResult, id: ItemId, item: &Item) -> Result<(), PlanError> {
    let (argv, shown_at) = match &item.clean {
        CleanMethod::ToolCommand { argv } => (argv, item.path.as_path()),
        CleanMethod::ToolCommandAt { argv, path } => (argv, path.as_path()),
        _ => return Ok(()),
    };
    let exact = match argv.first().map(|program| basename(program)) {
        Some("virsh" | "git") => argv.last().is_some_and(|path| item.path == Path::new(path)),
        Some(program) if TOOLCHAIN_MANAGERS.contains(&program) => {
            uninstalls_exactly(argv, &item.path, scan.home())
        }
        _ => return Ok(()),
    };
    if exact && shown_at == item.path {
        Ok(())
    } else {
        Err(PlanError::ItemOutsideStep {
            item: id,
            step_display: item.clean.display(),
        })
    }
}

/// Refuses a merged user-level Step that claims an Item it does not remove,
/// naming the first such Item by id: its path lies under none of the trees
/// [`removed_trees`] reads from the Step's command. Only a Step covering more than one Item is checked.
/// A single Item may sit above what its command removes, as the `~/.cache`
/// remainder does over the children it names. A command that names no tree,
/// such as `gio trash --empty`, is not checked (D68).
fn check_merged_step(group: &[(ItemId, &Item)]) -> Result<(), PlanError> {
    let [(_, lead), _, ..] = group else {
        return Ok(());
    };
    // validate has already refused every `Err`; `None` names no tree.
    let Ok(Some(trees)) = removed_trees(&lead.clean) else {
        return Ok(());
    };
    match group
        .iter()
        .find(|(_, item)| !trees.iter().any(|tree| item.path.starts_with(tree)))
    {
        Some(&(item, _)) => Err(PlanError::ItemOutsideStep {
            item,
            step_display: lead.clean.display(),
        }),
        None => Ok(()),
    }
}

/// Refuses two user-level Steps that would remove the same thing twice. Two
/// Steps running the same command are `DuplicateCommand`; otherwise, a Step
/// whose removed tree equals or holds, component by component, a tree of
/// another Step is `OverlappingRemoval`. Steps are compared by lead Item id
/// and the first failing pair wins. A command that names no tree, such as
/// `gio trash --empty`, is only checked for duplicates. Gated Steps are not
/// checked (D69).
fn check_user_steps(groups: &[Group<'_>]) -> Result<(), PlanError> {
    let mut leads: Vec<(ItemId, &Item)> = groups
        .iter()
        .filter_map(|group| group.first().copied())
        .filter(|(_, item)| !item.needs_root())
        .collect();
    leads.sort_by_key(|&(id, _)| id);
    let mut seen: BTreeMap<Vec<Vec<String>>, ItemId> = BTreeMap::new();
    for &(id, lead) in &leads {
        let commands = lead.clean.commands();
        if let Some(&first) = seen.get(&commands) {
            return Err(PlanError::DuplicateCommand { first, second: id });
        }
        seen.insert(commands, id);
    }
    // validate has already refused every `Err`; `None` names no tree.
    let trees: Vec<(ItemId, Vec<&Path>)> = leads
        .iter()
        .filter_map(|&(id, lead)| match removed_trees(&lead.clean) {
            Ok(Some(trees)) => Some((id, trees.into_iter().map(Path::new).collect())),
            _ => None,
        })
        .collect();
    for (i, (first, first_trees)) in trees.iter().enumerate() {
        for (second, second_trees) in &trees[i + 1..] {
            if holds(first_trees, second_trees) {
                return Err(PlanError::OverlappingRemoval {
                    outer: *first,
                    inner: *second,
                });
            }
            if holds(second_trees, first_trees) {
                return Err(PlanError::OverlappingRemoval {
                    outer: *second,
                    inner: *first,
                });
            }
        }
    }
    Ok(())
}

/// Refuses, as [`PlanError::OverlappingRemoval`], a Move Step whose source
/// lies in a tree that one of `steps` removes: that Step could run first and
/// delete the file the user asked to keep elsewhere (D315).
fn check_move_survives(step: &Step, moved: ItemId, steps: &[Step]) -> Result<(), PlanError> {
    let StepKind::Move { source, .. } = &step.kind else {
        return Ok(());
    };
    let remover = steps
        .iter()
        .filter(|s| !matches!(s.kind, StepKind::Move { .. }))
        .find(|s| s.removed_operands().iter().any(|t| source.starts_with(t)));
    match remover.and_then(|s| s.item_ids.first()) {
        Some(&outer) => Err(PlanError::OverlappingRemoval {
            outer,
            inner: moved,
        }),
        None => Ok(()),
    }
}

/// Whether a tree of `outer` equals or holds a tree of `inner`.
fn holds(outer: &[&Path], inner: &[&Path]) -> bool {
    inner
        .iter()
        .any(|tree| outer.iter().any(|ancestor| tree.starts_with(ancestor)))
}

/// Refuses a `find` without `-xdev` or its synonym `-mount`. The find row
/// pins `-xdev` through [`FIND_SUFFIX`], so a listed argv always passes; this
/// stays as defence in depth, should a row ever loosen that suffix (D66).
/// Other programs pass: a listed `rm` starts with [`RM_PREFIX`], which
/// carries `--one-file-system`.
fn check_one_filesystem(id: ItemId, argv: &[String]) -> Result<(), PlanError> {
    let Some((program, args)) = argv.split_first() else {
        return Ok(());
    };
    let bounded = basename(program) != "find" || args.iter().any(|a| a == "-xdev" || a == "-mount");
    if bounded {
        Ok(())
    } else {
        Err(PlanError::CrossesFilesystems {
            item: id,
            argv: argv.to_vec(),
        })
    }
}

/// The paths a `rm` or `chmod` acts on: every argument after `prefix`,
/// [`RM_PREFIX`] or [`CHMOD_PREFIX`], and likewise a `virsh`'s after
/// [`VIRSH_VOL_DELETE`]. `None` when `args` do not start with
/// that prefix, so no argument is skipped unchecked.
fn operands_after<'a>(args: &'a [String], prefix: &[&str]) -> Option<Vec<&'a str>> {
    if args.len() < prefix.len() || args.iter().zip(prefix).any(|(arg, flag)| arg != flag) {
        return None;
    }
    Some(args[prefix.len()..].iter().map(String::as_str).collect())
}

/// The starting points of `find`: the arguments before the first option or
/// expression operator. On a listed argv, that is everything before
/// [`FIND_SUFFIX`].
fn find_start_points(args: &[String]) -> Vec<&str> {
    args.iter()
        .map(String::as_str)
        .take_while(|a| is_find_start_point(a))
        .collect()
}

/// Whether `find` reads `arg` as a starting point rather than an option or
/// an expression operator.
fn is_find_start_point(arg: &str) -> bool {
    !arg.starts_with('-') && !matches!(arg, "(" | ")" | "!" | ",")
}

/// Every value of `flag` in `args`, given as `flag <v>` or `flag=<v>`, in
/// order. `None` when `flag` is the last argument, with no value after it.
fn flag_values<'a>(args: &'a [String], flag: &str) -> Option<Vec<&'a str>> {
    let mut values = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == flag {
            values.push(args.next()?.as_str());
        } else if let Some(value) = arg.strip_prefix(flag).and_then(|v| v.strip_prefix('=')) {
            values.push(value);
        }
    }
    Some(values)
}

/// Why a move's `target_dir` is refused, if it is: it is not UTF-8,
/// [`lexical_reason`], it is not canonical, or it holds shell syntax. Only
/// lexical; the Run's preflight resolves the folder (D265).
fn unsafe_target_reason(target_dir: &Path) -> Option<UnsafePath> {
    let Some(target) = target_dir.to_str() else {
        return Some(UnsafePath::NonUtf8);
    };
    lexical_reason(target_dir)
        .or_else(|| (!is_canonical(target)).then_some(UnsafePath::NotCanonical))
        .or_else(|| has_shell_syntax(target).then_some(UnsafePath::ShellSyntax))
}

/// Why `path` cannot be shown exactly, if it cannot: it is relative, or has
/// a `..` component.
fn lexical_reason(path: &Path) -> Option<UnsafePath> {
    if !path.is_absolute() {
        Some(UnsafePath::Relative)
    } else if path.components().any(|c| c == Component::ParentDir) {
        Some(UnsafePath::ParentComponent)
    } else {
        None
    }
}

/// Why removing `operand` is refused, if it is: [`lexical_reason`], then
/// [`unsafe_remove_path`], then canonical form. The raw string is what runs,
/// so any operand that passes the first two must also be canonical; that
/// check comes last so a path refused for what it names keeps that reason.
fn unsafe_reason(scan: &ScanResult, operand: &str) -> Option<UnsafePath> {
    let path = Path::new(operand);
    lexical_reason(path)
        .or_else(|| unsafe_remove_path(path, scan.home(), scan.mount_points()))
        .or_else(|| (!is_canonical(operand)).then_some(UnsafePath::NotCanonical))
}

/// Why removing `path` would reach what nobody chose, if it would: it is
/// `/` ([`UnsafePath::Root`]), `home` ([`UnsafePath::Home`]), an ancestor
/// of `home` ([`UnsafePath::HomeAncestor`]), one of `mount_points`
/// ([`UnsafePath::MountRoot`]), or holds one ([`UnsafePath::HoldsMountPoint`]):
/// `--one-file-system` and `-xdev` would only skip the mount, leaving a
/// removal nobody was shown. First match wins, in that order.
///
/// Paths compare component by component, which drops a trailing `/`, a `//`
/// and a `.` component, so `/home/ana/` is still home. Every check is
/// lexical: the Run's preflight must resolve each operand, symlinks
/// included, and re-run this on the resolved path, refusing the Run on any
/// hit; otherwise a symlinked ancestor of home lets an operand that names
/// home under another path pass (D62).
pub fn unsafe_remove_path(
    path: &Path,
    home: &Path,
    mount_points: &[PathBuf],
) -> Option<UnsafePath> {
    if path == Path::new("/") {
        Some(UnsafePath::Root)
    } else if path == home {
        Some(UnsafePath::Home)
    } else if home.starts_with(path) {
        Some(UnsafePath::HomeAncestor)
    } else if mount_points.iter().any(|mount| path == mount) {
        Some(UnsafePath::MountRoot)
    } else if mount_points
        .iter()
        .any(|mount| mount.starts_with(path) && mount != path)
    {
        Some(UnsafePath::HoldsMountPoint)
    } else {
        None
    }
}

/// Whether `operand` has no trailing `/`, no `//` and no `.` component.
/// Symlinks are not resolved here; the Run's preflight must resolve them
/// and re-run [`unsafe_remove_path`] on the result.
fn is_canonical(operand: &str) -> bool {
    !(operand.len() > 1 && operand.ends_with('/')
        || operand.contains("//")
        || operand.contains("/./")
        || operand.ends_with("/."))
}

/// The Items one Step covers, in ascending id order.
type Group<'a> = Vec<(ItemId, &'a Item)>;

/// What Items merge by: their Category and [`MergeOn`].
type MergeKey = (Category, MergeOn);

/// What, beside the Category, Items must share to merge into one Step.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum MergeOn {
    /// A `SnapperDelete` of this config, whatever its ids: the Step deletes
    /// the union of them.
    SnapperConfig(String),
    /// Exactly these commands.
    Commands(Vec<Vec<String>>),
}

impl MergeOn {
    /// What an Item running `clean` merges on.
    fn of(clean: &CleanMethod) -> Self {
        match clean {
            CleanMethod::Privileged {
                op: PrivilegedOp::SnapperDelete { config, .. },
            } => Self::SnapperConfig(config.clone()),
            other => Self::Commands(other.commands()),
        }
    }
}

/// The Items of each Step. `items` must be in ascending id order. Two
/// never-merging Items with the same command still get a Step each, which
/// [`check_user_steps`] refuses.
fn group<'a>(items: &[(ItemId, &'a Item)]) -> Vec<Group<'a>> {
    let mut groups = Vec::new();
    let mut merged: BTreeMap<MergeKey, Group<'a>> = BTreeMap::new();
    for &(id, item) in items {
        if never_merges(&item.clean) {
            groups.push(vec![(id, item)]);
        } else {
            merged
                .entry((item.category, MergeOn::of(&item.clean)))
                .or_default()
                .push((id, item));
        }
    }
    groups.extend(merged.into_values());
    groups
}

/// Whether an Item always gets a Step of its own: each such command removes
/// one tree, which merging would hide.
fn never_merges(clean: &CleanMethod) -> bool {
    match clean {
        CleanMethod::RemoveTree { .. }
        | CleanMethod::RemoveReadOnlyTree { .. }
        | CleanMethod::ToolCommandAt { .. }
        | CleanMethod::InSteam { .. } => true,
        CleanMethod::ToolCommand { argv } => argv.first().is_some_and(|program| {
            matches!(basename(program), "rm" | "find" | "cargo" | "virsh" | "git")
        }),
        CleanMethod::Privileged { .. } => false,
    }
}

/// The text after the last `/` of a program name.
fn basename(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// The Step covering `group`, whose lowest-id Item is `lead`. Its id is
/// assigned by [`order`]. Only Items' [`CleanMethod`]s reach it, so its
/// catch-all user arm never builds a Move Step; [`build_move_step`] does.
fn build_step(
    lead_id: ItemId,
    lead: &Item,
    group: &[(ItemId, &Item)],
    home: &Path,
) -> Result<Step, PlanError> {
    let (kind, display) = match &lead.clean {
        CleanMethod::Privileged { op } => {
            let op = merged_op(op, group);
            let display = CleanMethod::Privileged { op: op.clone() }.display();
            (StepKind::Privileged { op }, display)
        }
        user => {
            let mut argvs = user.commands();
            let kind = match argvs.len() {
                0 => return Err(PlanError::EmptyArgv { item: lead_id }),
                1 => StepKind::UserCommand {
                    argv: argvs.remove(0),
                },
                _ => StepKind::UserCommands { argvs },
            };
            (kind, user.display())
        }
    };
    let mut labels: Vec<&str> = Vec::new();
    for (_, item) in group {
        if !labels.contains(&item.label) {
            labels.push(item.label);
        }
    }
    Ok(Step {
        id: StepId(0),
        title: labels.join(", "),
        category: lead.category,
        item_ids: group.iter().map(|&(id, _)| id).collect(),
        item_paths: group.iter().map(|(_, item)| item.path.clone()).collect(),
        display,
        needs_root: matches!(kind, StepKind::Privileged { .. }),
        kind,
        expected_bytes: group
            .iter()
            .fold(0, |sum: u64, (_, item)| sum.saturating_add(item.size_bytes)),
        depends_on: Vec::new(),
        project_roots: project_roots(group, home),
    })
}

/// The detectors whose Items a Move Step may copy and remove (D261): the
/// `vm-image` and `large-file` detectors' ids.
const MOVABLE_DETECTORS: &[&str] = &["vm-image", "large-file"];

/// The leading arguments of a Move Step's four argvs, each followed by its
/// operands: `<src> <dst>`, `<dst>`, `<src> <dst>` and `<src>` (D264). No
/// [`USER_PROGRAMS`] row admits any of them, so an Item's [`CleanMethod`]
/// can never run one; only [`move_argvs`] writes them.
const MOVE_COPY: &[&str] = &[
    "cp",
    "--no-dereference",
    "--no-target-directory",
    "--no-clobber",
    "--sparse=auto",
    "--preserve=timestamps",
    "--",
];
/// See [`MOVE_COPY`].
const MOVE_SYNC: &[&str] = &["sync", "--data", "--"];
/// See [`MOVE_COPY`].
const MOVE_VERIFY: &[&str] = &["cmp", "--silent", "--"];
/// See [`MOVE_COPY`]. File-only: no `-r`, so it never removes a directory.
const MOVE_REMOVE: &[&str] = &["rm", "--"];

/// The four pinned argvs that move `source` to `destination`, in the order
/// they run (D264).
fn move_argvs(source: &str, destination: &str) -> Vec<Vec<String>> {
    let argv = |prefix: &[&str], operands: &[&str]| -> Vec<String> {
        prefix
            .iter()
            .chain(operands)
            .map(|arg| arg.to_string())
            .collect()
    };
    vec![
        argv(MOVE_COPY, &[source, destination]),
        argv(MOVE_SYNC, &[destination]),
        argv(MOVE_VERIFY, &[source, destination]),
        argv(MOVE_REMOVE, &[source]),
    ]
}

/// The Move Step for `request`: one Step of its own, never merged, run as
/// the user (D262), expecting to free the Item's size. Its id is assigned by
/// [`order`]. Refuses an unknown Item, a non-UTF-8 path, an Item that cannot
/// be selected, an Item no movable detector found, a source the remove-path
/// rule refuses, an unsafe target folder, a destination that is or lies
/// inside the source, and an argv the shell rule refuses.
fn build_move_step(scan: &ScanResult, request: &MoveRequest) -> Result<Step, PlanError> {
    let id = request.item;
    let item = scan.item(id).ok_or(PlanError::UnknownItem(id))?;
    let Some(source) = item.path.to_str() else {
        return Err(PlanError::NonUtf8ItemPath(id));
    };
    if item.unavailable.is_some() {
        return Err(PlanError::Unavailable { item: id });
    }
    if !MOVABLE_DETECTORS.contains(&item.detector) {
        return Err(PlanError::MoveNotAllowed { id });
    }
    let refuse = |reason| PlanError::UnsafeRemovePath {
        item: id,
        path: source.to_string(),
        reason,
    };
    if let Some(reason) = unsafe_reason(scan, source) {
        return Err(refuse(reason));
    }
    // `/` and a trailing `..` have no file name; both were refused above.
    let name = item
        .path
        .file_name()
        .ok_or_else(|| refuse(UnsafePath::MissingOperand))?;
    if let Some(reason) = unsafe_target_reason(&request.target_dir) {
        return Err(PlanError::UnsafeMoveTarget { id, reason });
    }
    let destination = request.target_dir.join(name);
    if destination.starts_with(&item.path) {
        return Err(PlanError::MoveOntoSource { id });
    }
    let argvs = move_argvs(source, &destination.to_string_lossy());
    for argv in &argvs {
        check_shell_rule(id, argv)?;
    }
    let display = argvs
        .iter()
        .map(|argv| display_argv(argv))
        .collect::<Vec<_>>()
        .join("\n");
    let group = [(id, item)];
    Ok(Step {
        id: StepId(0),
        title: item.label.to_string(),
        category: item.category,
        item_ids: vec![id],
        item_paths: vec![item.path.clone()],
        display,
        kind: StepKind::Move {
            source: item.path.clone(),
            destination,
            argvs,
        },
        needs_root: false,
        expected_bytes: item.size_bytes,
        depends_on: Vec::new(),
        project_roots: project_roots(&group, scan.home()),
    })
}

/// The op of the gated Step covering `group`, whose lead Item runs `op`. A
/// `SnapperDelete` deletes every snapshot of the group, ascending and once
/// each; [`group`] merged every other op only with Items running it exactly.
fn merged_op(op: &PrivilegedOp, group: &[(ItemId, &Item)]) -> PrivilegedOp {
    let PrivilegedOp::SnapperDelete { config, .. } = op else {
        return op.clone();
    };
    let ids: BTreeSet<u32> = group
        .iter()
        .filter_map(|(_, item)| match &item.clean {
            CleanMethod::Privileged {
                op: PrivilegedOp::SnapperDelete { ids, .. },
            } => Some(ids),
            _ => None,
        })
        .flatten()
        .copied()
        .collect();
    PrivilegedOp::SnapperDelete {
        config: config.clone(),
        ids: ids.into_iter().collect(),
    }
}

/// [`Step::project_roots`] of the Step covering `group`, in a Scan whose home
/// is `home`.
fn project_roots(group: &[(ItemId, &Item)], home: &Path) -> Vec<PathBuf> {
    let groups = group.iter().filter_map(|(_, item)| {
        let owner = item.owner.as_ref()?;
        if owner.kind == OwnerKind::Worktree {
            return None;
        }
        owner.group.clone()
    });
    let manifests = group
        .iter()
        .flat_map(|(_, item)| manifest_dirs(&item.clean));
    let mut roots: Vec<PathBuf> = Vec::new();
    for root in groups.chain(manifests) {
        if !home.starts_with(&root) && !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

/// The directory of each `--manifest-path` a `cargo` command names.
fn manifest_dirs(clean: &CleanMethod) -> Vec<PathBuf> {
    let CleanMethod::ToolCommand { argv } = clean else {
        return Vec::new();
    };
    match argv.split_first() {
        Some((program, args)) if basename(program) == "cargo" => {
            flag_values(args, "--manifest-path")
                .unwrap_or_default()
                .into_iter()
                .filter_map(|manifest| Path::new(manifest).parent())
                .map(Path::to_path_buf)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// User-level Steps, then gated ones, each group in [`Step::sort_key`]
/// order, numbered from 1.
fn order(steps: Vec<Step>) -> Vec<Step> {
    let (mut ordered, mut gated): (Vec<Step>, Vec<Step>) =
        steps.into_iter().partition(|step| !step.needs_root);
    ordered.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    gated.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    ordered.append(&mut gated);
    // Every Step covers an Item held in memory, so there are never more
    // than u32::MAX of them and the zip drops none.
    ordered
        .into_iter()
        .zip(1..=u32::MAX)
        .map(|(mut step, id)| {
            step.id = StepId(id);
            step
        })
        .collect()
}

/// The version tag every fingerprint starts with. Bump it when the encoding
/// below changes.
/// `v2` added the Move kind, tagged `2`, with its source and destination.
/// The UserCommands kind, tagged `3`, left every earlier encoding as it was,
/// so it did not bump the version.
const FINGERPRINT_VERSION: &str = "leteo-plan-v2";

/// Hashes what each ordered Step does and to what. Titles are cosmetic and
/// Item ids are Scan-scoped, so neither is hashed.
fn fingerprint(steps: &[Step]) -> Fingerprint {
    let mut encoder = Encoder::new();
    encoder.str(FINGERPRINT_VERSION);
    encoder.len(steps.len());
    for step in steps {
        let commands = match &step.kind {
            StepKind::UserCommand { argv } => {
                encoder.u8(0);
                vec![argv.clone()]
            }
            StepKind::UserCommands { argvs } => {
                encoder.u8(3);
                argvs.clone()
            }
            StepKind::Privileged { op } => {
                encoder.u8(1);
                op.commands()
            }
            StepKind::Move {
                source,
                destination,
                argvs,
            } => {
                encoder.u8(2);
                // from_selection refuses a non-UTF-8 source; the destination
                // is hashed as its argvs hold it.
                encoder.str(&source.to_string_lossy());
                encoder.str(&destination.to_string_lossy());
                argvs.clone()
            }
        };
        encoder.len(commands.len());
        for argv in &commands {
            encoder.len(argv.len());
            for arg in argv {
                encoder.str(arg);
            }
        }
        encoder.u8(u8::from(step.needs_root));
        encoder.str(rail_id(step.category));
        encoder.str(&step.display);
        encoder.len(step.item_paths.len());
        for path in &step.item_paths {
            // from_selection refuses a non-UTF-8 path, so the lossy form is
            // the exact one.
            encoder.str(&path.to_string_lossy());
        }
        encoder.u64(step.expected_bytes);
        encoder.len(step.depends_on.len());
        for dep in &step.depends_on {
            encoder.u64(u64::from(dep.0));
        }
    }
    Fingerprint::from_hash(encoder.finish())
}

/// The Category's serde name, spelled out so a serde rename cannot silently
/// change every fingerprint.
fn rail_id(category: Category) -> &'static str {
    match category {
        Category::BuildArtifacts => "build-artifacts",
        Category::PackageCaches => "package-caches",
        Category::Containers => "containers",
        Category::Snapshots => "snapshots",
        Category::LargeFilesGames => "large-files",
        Category::SystemApps => "system-apps",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Owner, OwnerKind, Safety, Staleness};

    const HOME: &str = "/home/ana";

    /// The one `uv cache clean` shape the uv row admits: its cache pinned.
    const UV_CLEAN: &[&str] = &["uv", "cache", "clean", "--cache-dir", "/home/ana/.cache/uv"];

    /// The one `pip cache purge` shape the pip row admits: its cache pinned.
    const PIP_PURGE: &[&str] = &[
        "pip",
        "cache",
        "purge",
        "--cache-dir",
        "/home/ana/.cache/pip",
    ];

    fn item(path: &str, category: Category, size: u64, clean: CleanMethod) -> Item {
        Item {
            path: PathBuf::from(path),
            category,
            safety: Safety::Regenerates,
            clean,
            size_bytes: size,
            staleness: Staleness::Unknown,
            orphaned: false,
            project: None,
            detector: "test",
            label: "Test",
            recurrence_tip: None,
            note: None,
            owner: None,
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
            agent_worktree: None,
        }
    }

    fn tool(argv: &[&str]) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: argv.iter().map(|a| a.to_string()).collect(),
        }
    }

    fn tree(path: &str) -> CleanMethod {
        CleanMethod::RemoveTree {
            path: PathBuf::from(path),
        }
    }

    fn privileged(op: PrivilegedOp) -> CleanMethod {
        CleanMethod::Privileged { op }
    }

    fn cargo_clean(project: &str) -> CleanMethod {
        let target = format!("{project}/target");
        tool(&[
            "cargo",
            "clean",
            "--manifest-path",
            &format!("{project}/Cargo.toml"),
            "--target-dir",
            &target,
            "--config",
            &cargo_build_dir_config(&target),
        ])
    }

    fn scan(items: Vec<Item>) -> ScanResult {
        ScanResult::new(
            PathBuf::from(HOME),
            vec![
                PathBuf::from("/"),
                PathBuf::from("/home"),
                PathBuf::from("/mnt/data"),
            ],
            items,
        )
    }

    fn ids(positions: &[usize]) -> Vec<ItemId> {
        positions.iter().map(|&n| ItemId(n)).collect()
    }

    fn plan_all(scan: &ScanResult) -> Plan {
        let all: Vec<ItemId> = scan.items().map(|(id, _)| id).collect();
        Plan::from_selection(scan, &all, &[]).unwrap()
    }

    /// Privileged and user-level Items across five Categories, a Privileged
    /// one first in Scan order.
    fn mixed_scan() -> ScanResult {
        scan(vec![
            item(
                "/var/cache/pacman/pkg",
                Category::PackageCaches,
                4096,
                privileged(PrivilegedOp::PaccacheTrim {
                    keep: 2,
                    keep_uninstalled: 0,
                }),
            ),
            item(
                "/home/ana/p/target",
                Category::BuildArtifacts,
                100,
                tree("/home/ana/p/target"),
            ),
            item(
                "/var/lib/systemd/coredump",
                Category::SystemApps,
                300,
                privileged(PrivilegedOp::CoredumpClean),
            ),
            item(
                "/home/ana/.cache/uv",
                Category::PackageCaches,
                200,
                tool(UV_CLEAN),
            ),
            item(
                "/.snapshots",
                Category::Snapshots,
                9000,
                privileged(PrivilegedOp::SnapperDelete {
                    config: "root".into(),
                    ids: vec![12],
                }),
            ),
            item(
                "/home/ana/Games/big.iso",
                Category::LargeFilesGames,
                5000,
                tree("/home/ana/Games/big.iso"),
            ),
        ])
    }

    #[test]
    fn a_selection_with_two_uv_items_yields_one_uv_cache_clean_step() {
        let scan = scan(vec![
            item(
                "/home/ana/.cache/uv/wheels-v5",
                Category::PackageCaches,
                1024,
                tool(UV_CLEAN),
            ),
            item(
                "/home/ana/.cache/uv/archive-v0",
                Category::PackageCaches,
                2048,
                tool(UV_CLEAN),
            ),
        ]);
        let plan = Plan::from_selection(&scan, &ids(&[1, 0, 1]), &[]).unwrap();
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        assert_eq!(
            step.kind(),
            &StepKind::UserCommand {
                argv: UV_CLEAN.iter().map(|a| a.to_string()).collect(),
            }
        );
        assert_eq!(step.item_ids(), ids(&[0, 1]));
        assert_eq!(
            step.item_paths(),
            [
                PathBuf::from("/home/ana/.cache/uv/wheels-v5"),
                PathBuf::from("/home/ana/.cache/uv/archive-v0"),
            ]
        );
        assert_eq!(step.expected_bytes(), 3072);
        assert_eq!(
            step.display(),
            "uv cache clean --cache-dir /home/ana/.cache/uv"
        );
        assert_eq!(step.title(), "Test");
        assert!(!step.needs_root());
    }

    #[test]
    fn a_merged_step_refuses_an_item_outside_its_removed_tree() {
        let uv = scan(vec![
            item(
                "/home/ana/.cache/uv/wheels-v5",
                Category::PackageCaches,
                1024,
                tool(UV_CLEAN),
            ),
            item(
                "/home/ana/.local/share/uv",
                Category::PackageCaches,
                2048,
                tool(UV_CLEAN),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&uv, &ids(&[0, 1]), &[]),
            Err(PlanError::ItemOutsideStep {
                item: ItemId(1),
                step_display: "uv cache clean --cache-dir /home/ana/.cache/uv".into(),
            })
        );
        // Alone, either Item is one Step and is not checked against its tree.
        assert!(Plan::from_selection(&uv, &ids(&[1]), &[]).is_ok());

        // `gio trash --empty` names no tree: it empties the Trash through gio,
        // so Items at unrelated paths still merge.
        let gio = &["gio", "trash", "--empty"];
        let trash = scan(vec![
            item(
                "/home/ana/.local/share/Trash",
                Category::SystemApps,
                10,
                tool(gio),
            ),
            item(
                "/home/ana/.cache/trash",
                Category::SystemApps,
                20,
                tool(gio),
            ),
        ]);
        let plan = plan_all(&trash);
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        assert_eq!(step.item_ids(), ids(&[0, 1]));
        assert_eq!(step.expected_bytes(), 30);
    }

    #[test]
    fn rm_fallbacks_and_cargo_clean_stay_one_step_per_path() {
        let scan = scan(vec![
            item(
                "/home/ana/a/target",
                Category::BuildArtifacts,
                10,
                tree("/home/ana/a/target"),
            ),
            item(
                "/home/ana/b/target",
                Category::BuildArtifacts,
                20,
                tree("/home/ana/b/target"),
            ),
            item(
                "/home/ana/c/target",
                Category::BuildArtifacts,
                30,
                cargo_clean("/home/ana/c"),
            ),
            item(
                "/home/ana/d/target",
                Category::BuildArtifacts,
                40,
                cargo_clean("/home/ana/d"),
            ),
        ]);
        let plan = plan_all(&scan);
        assert_eq!(plan.steps().len(), 4);
        let mut covered: Vec<ItemId> = Vec::new();
        for step in plan.steps() {
            assert_eq!(step.item_ids().len(), 1, "{step:?}");
            covered.extend(step.item_ids());
        }
        covered.sort();
        assert_eq!(covered, ids(&[0, 1, 2, 3]));
    }

    #[test]
    fn user_level_steps_precede_every_privileged_step() {
        let scan = mixed_scan();
        assert!(scan.item(ItemId(0)).unwrap().needs_root());
        assert!(!scan.item(ItemId(1)).unwrap().needs_root());
        let plan = plan_all(&scan);
        let steps = plan.steps();
        let last_user = steps.iter().rposition(|s| !s.needs_root()).unwrap();
        let first_gate = steps.iter().position(Step::needs_root).unwrap();
        assert!(last_user < first_gate, "{:?}", plan.dry_run());
        assert_eq!(steps.iter().filter(|s| s.needs_root()).count(), 3);
        assert_eq!(steps.iter().filter(|s| !s.needs_root()).count(), 3);
    }

    #[test]
    fn steps_sort_by_category_then_size_descending() {
        let scan = scan(vec![
            item(
                "/home/ana/.cache/uv",
                Category::PackageCaches,
                100,
                tool(UV_CLEAN),
            ),
            item(
                "/home/ana/a/target",
                Category::BuildArtifacts,
                10,
                tree("/home/ana/a/target"),
            ),
            item(
                "/home/ana/c/target",
                Category::BuildArtifacts,
                500,
                tree("/home/ana/c/target"),
            ),
            item(
                "/home/ana/.local/share/uv",
                Category::PackageCaches,
                900,
                tool(&[
                    "uv",
                    "cache",
                    "clean",
                    "--cache-dir=/home/ana/.local/share/uv",
                ]),
            ),
            item(
                "/home/ana/b/target",
                Category::BuildArtifacts,
                500,
                tree("/home/ana/b/target"),
            ),
        ]);
        let plan = plan_all(&scan);
        let displays: Vec<&str> = plan.steps().iter().map(Step::display).collect();
        assert_eq!(
            displays,
            [
                "rm -rf --one-file-system -- /home/ana/b/target",
                "rm -rf --one-file-system -- /home/ana/c/target",
                "rm -rf --one-file-system -- /home/ana/a/target",
                "uv cache clean --cache-dir=/home/ana/.local/share/uv",
                "uv cache clean --cache-dir /home/ana/.cache/uv",
            ]
        );
        let step_ids: Vec<u32> = plan.steps().iter().map(|s| s.id().get()).collect();
        assert_eq!(step_ids, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn an_unknown_item_id_is_refused() {
        let scan = mixed_scan();
        assert_eq!(
            Plan::from_selection(&scan, &ids(&[0, 9, 7]), &[]),
            Err(PlanError::UnknownItem(ItemId(7)))
        );
    }

    #[test]
    fn an_unavailable_item_is_refused() {
        let pacman = |unavailable| Item {
            unavailable,
            ..item(
                "/var/cache/pacman/pkg",
                Category::PackageCaches,
                4096,
                privileged(PrivilegedOp::PaccacheTrim {
                    keep: 2,
                    keep_uninstalled: 0,
                }),
            )
        };
        let target = || {
            item(
                "/home/ana/p/target",
                Category::BuildArtifacts,
                100,
                tree("/home/ana/p/target"),
            )
        };

        // Control: the same Item plans when it is available.
        let available = scan(vec![target(), pacman(None)]);
        assert!(Plan::from_selection(&available, &ids(&[0, 1]), &[]).is_ok());

        let missing = scan(vec![target(), pacman(Some("Install the tool."))]);
        let refused = Plan::from_selection(&missing, &ids(&[0, 1]), &[]);
        assert_eq!(refused, Err(PlanError::Unavailable { item: ItemId(1) }));
        assert!(Plan::from_selection(&missing, &ids(&[0]), &[]).is_ok());
    }

    #[test]
    fn a_steam_game_is_refused_and_never_becomes_a_step() {
        let game = |unavailable| Item {
            unavailable,
            ..item(
                "/home/ana/.local/share/Steam/steamapps/common/Portal 2",
                Category::LargeFilesGames,
                4096,
                CleanMethod::in_steam(620),
            )
        };
        let target = item(
            "/home/ana/p/target",
            Category::BuildArtifacts,
            100,
            tree("/home/ana/p/target"),
        );
        let listed = scan(vec![
            target.clone(),
            game(Some("Uninstall or move it in Steam.")),
        ]);
        assert_eq!(
            Plan::from_selection(&listed, &ids(&[0, 1]), &[]),
            Err(PlanError::Unavailable { item: ItemId(1) })
        );
        // Even marked available, it has no command to run.
        let forced = scan(vec![target, game(None)]);
        assert_eq!(
            Plan::from_selection(&forced, &ids(&[0, 1]), &[]),
            Err(PlanError::EmptyArgv { item: ItemId(1) })
        );
    }

    #[test]
    fn every_step_display_equals_its_clean_method_display() {
        let scan = mixed_scan();
        let plan = plan_all(&scan);
        for step in plan.steps() {
            for &id in step.item_ids() {
                assert_eq!(step.display(), scan.item(id).unwrap().clean.display());
            }
        }
    }

    #[test]
    fn dry_run_lists_every_step_in_order() {
        let scan = scan(vec![
            item(
                "/var/log/journal",
                Category::SystemApps,
                1 << 30,
                privileged(PrivilegedOp::JournalVacuum {
                    max_size_bytes: 1 << 29,
                }),
            ),
            item(
                "/home/ana/.cache/uv",
                Category::PackageCaches,
                100,
                tool(UV_CLEAN),
            ),
            item(
                "/home/ana/p/target",
                Category::BuildArtifacts,
                10,
                tree("/home/ana/p/target"),
            ),
        ]);
        let plan = plan_all(&scan);
        assert_eq!(
            plan.dry_run(),
            [
                "1. rm -rf --one-file-system -- /home/ana/p/target",
                "2. uv cache clean --cache-dir /home/ana/.cache/uv",
                "3. [gate] /usr/bin/journalctl --vacuum-size=536870912",
            ]
        );
    }

    #[test]
    fn a_single_privileged_item_becomes_one_gated_step() {
        let op = PrivilegedOp::CoredumpClean;
        let scan = scan(vec![item(
            "/var/lib/systemd/coredump",
            Category::SystemApps,
            300,
            privileged(op.clone()),
        )]);
        let plan = plan_all(&scan);
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        assert_eq!(step.kind(), &StepKind::Privileged { op: op.clone() });
        assert!(step.needs_root());
        assert_eq!(step.display(), privileged(op).display());
        assert_eq!(step.id().get(), 1);
    }

    #[test]
    fn equal_user_commands_in_different_categories_are_refused() {
        let scan = scan(vec![
            item(
                "/home/ana/.cache/uv",
                Category::PackageCaches,
                100,
                tool(UV_CLEAN),
            ),
            item(
                "/home/ana/.local/share/Trash",
                Category::SystemApps,
                10,
                tool(&["gio", "trash", "--empty"]),
            ),
            item(
                "/home/ana/.cache/trash",
                Category::PackageCaches,
                20,
                tool(&["gio", "trash", "--empty"]),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&scan, &ids(&[2, 1, 0]), &[]),
            Err(PlanError::DuplicateCommand {
                first: ItemId(1),
                second: ItemId(2),
            })
        );
        // Either one alone still plans.
        assert!(Plan::from_selection(&scan, &ids(&[0, 2]), &[]).is_ok());
    }

    #[test]
    fn user_steps_removing_nested_or_equal_trees_are_refused() {
        let overlap = |outer: CleanMethod, inner: CleanMethod| {
            // The inner Step's Item comes first, so the refusal must not
            // depend on which Item has the lower id.
            let scan = scan(vec![
                item("/home/ana/x", Category::PackageCaches, 10, inner),
                item("/home/ana/y", Category::BuildArtifacts, 20, outer),
            ]);
            Plan::from_selection(&scan, &ids(&[0, 1]), &[])
        };
        let refused = Err(PlanError::OverlappingRemoval {
            outer: ItemId(1),
            inner: ItemId(0),
        });
        assert_eq!(overlap(tree("/home/ana/.cache"), tool(UV_CLEAN)), refused);
        assert_eq!(
            overlap(tree("/home/ana/p"), cargo_clean("/home/ana/p")),
            refused
        );
        assert_eq!(
            overlap(
                tool(&[
                    "find",
                    "/home/ana/.local/share/Trash",
                    "-xdev",
                    "-mindepth",
                    "1",
                    "-delete",
                ]),
                tree("/home/ana/.local/share/Trash/files"),
            ),
            refused
        );
        // Equal trees under different commands overlap too, as a `cargo
        // clean` does with the fallback for its own target; the lower lead
        // id is then the outer one.
        let equal = scan(vec![
            item(
                "/home/ana/p/target",
                Category::BuildArtifacts,
                10,
                tree("/home/ana/p/target"),
            ),
            item(
                "/home/ana/p/target",
                Category::BuildArtifacts,
                10,
                cargo_clean("/home/ana/p"),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&equal, &ids(&[0, 1]), &[]),
            Err(PlanError::OverlappingRemoval {
                outer: ItemId(0),
                inner: ItemId(1),
            })
        );
        // The first overlap in lead-id order wins.
        let two = scan(vec![
            item(
                "/home/ana/a",
                Category::BuildArtifacts,
                1,
                tree("/home/ana/a"),
            ),
            item(
                "/home/ana/b",
                Category::BuildArtifacts,
                1,
                tree("/home/ana/b"),
            ),
            item(
                "/home/ana/b/x",
                Category::BuildArtifacts,
                1,
                tree("/home/ana/b/x"),
            ),
            item(
                "/home/ana/a/x",
                Category::BuildArtifacts,
                1,
                tree("/home/ana/a/x"),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&two, &ids(&[0, 1, 2, 3]), &[]),
            Err(PlanError::OverlappingRemoval {
                outer: ItemId(0),
                inner: ItemId(3),
            })
        );
    }

    #[test]
    fn sibling_trees_and_unnamed_trees_do_not_overlap() {
        let scan = scan(vec![
            item(
                "/home/ana/a/target",
                Category::BuildArtifacts,
                10,
                tree("/home/ana/a/target"),
            ),
            item(
                "/home/ana/b/target",
                Category::BuildArtifacts,
                20,
                cargo_clean("/home/ana/b"),
            ),
            // A shared name prefix is not a shared tree.
            item(
                "/home/ana/a/target-old",
                Category::BuildArtifacts,
                30,
                tree("/home/ana/a/target-old"),
            ),
            // `gio trash --empty` names no tree, so it never overlaps.
            item(
                "/home/ana/.local/share/Trash",
                Category::SystemApps,
                40,
                tool(&["gio", "trash", "--empty"]),
            ),
            item(
                "/home/ana/.local/share/Trash/files",
                Category::SystemApps,
                50,
                tree("/home/ana/.local/share/Trash/files"),
            ),
        ]);
        assert_eq!(plan_all(&scan).steps().len(), 5);
    }

    #[test]
    fn gated_steps_are_not_checked_for_overlap() {
        let scan = scan(vec![
            item(
                "/var/lib/systemd/coredump",
                Category::SystemApps,
                10,
                privileged(PrivilegedOp::CoredumpClean),
            ),
            item(
                "/var/lib/systemd/coredump",
                Category::LargeFilesGames,
                20,
                privileged(PrivilegedOp::CoredumpClean),
            ),
        ]);
        assert_eq!(plan_all(&scan).steps().len(), 2);
    }

    #[test]
    fn identical_privileged_ops_merge_into_one_step() {
        let mut second = item(
            "/var/lib/systemd/coredump/old",
            Category::SystemApps,
            200,
            privileged(PrivilegedOp::CoredumpClean),
        );
        second.label = "Old dumps";
        let scan = scan(vec![
            item(
                "/var/lib/systemd/coredump",
                Category::SystemApps,
                100,
                privileged(PrivilegedOp::CoredumpClean),
            ),
            second,
        ]);
        let plan = plan_all(&scan);
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        assert_eq!(step.item_ids(), ids(&[0, 1]));
        assert_eq!(step.expected_bytes(), 300);
        assert_eq!(step.title(), "Test, Old dumps");
        assert!(step.needs_root());
    }

    /// The Snapshots Item for snapshot `number` of snapper config `config`.
    fn snapshot(config: &str, number: u32) -> Item {
        Item {
            safety: Safety::YourCall,
            ..item(
                &format!("snapper:{config}/{number}"),
                Category::Snapshots,
                u64::from(number),
                privileged(PrivilegedOp::SnapperDelete {
                    config: config.into(),
                    ids: vec![number],
                }),
            )
        }
    }

    #[test]
    fn snapshots_of_one_config_merge_into_one_snapper_delete_step() {
        let scan = scan(vec![snapshot("root", 412), snapshot("root", 413)]);
        for selection in [ids(&[0, 1]), ids(&[1, 0])] {
            let plan = Plan::from_selection(&scan, &selection, &[]).unwrap();
            let [step] = plan.steps() else {
                panic!("expected one Step, got {:?}", plan.steps());
            };
            assert_eq!(
                step.kind(),
                &StepKind::Privileged {
                    op: PrivilegedOp::SnapperDelete {
                        config: "root".into(),
                        ids: vec![412, 413],
                    },
                }
            );
            assert_eq!(step.item_ids(), ids(&[0, 1]));
            assert_eq!(
                step.item_paths(),
                [
                    PathBuf::from("snapper:root/412"),
                    PathBuf::from("snapper:root/413"),
                ]
            );
            assert_eq!(
                step.display(),
                "/usr/bin/snapper --config root delete 412 413"
            );
            assert_eq!(step.expected_bytes(), 825);
            assert!(step.needs_root());
        }
    }

    #[test]
    fn snapshots_list_their_ids_once_in_ascending_order() {
        let scan = scan(vec![
            snapshot("root", 413),
            snapshot("root", 412),
            Item {
                path: PathBuf::from("snapper:root/413b"),
                ..snapshot("root", 413)
            },
        ]);
        let plan = plan_all(&scan);
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        assert_eq!(
            step.kind(),
            &StepKind::Privileged {
                op: PrivilegedOp::SnapperDelete {
                    config: "root".into(),
                    ids: vec![412, 413],
                },
            }
        );
        assert_eq!(step.item_paths().len(), 3);
    }

    #[test]
    fn snapshots_of_different_configs_get_a_step_each() {
        let scan = scan(vec![snapshot("root", 412), snapshot("home", 7)]);
        let plan = plan_all(&scan);
        let ops: Vec<&StepKind> = plan.steps().iter().map(Step::kind).collect();
        assert_eq!(
            ops,
            [
                &StepKind::Privileged {
                    op: PrivilegedOp::SnapperDelete {
                        config: "root".into(),
                        ids: vec![412],
                    },
                },
                &StepKind::Privileged {
                    op: PrivilegedOp::SnapperDelete {
                        config: "home".into(),
                        ids: vec![7],
                    },
                },
            ]
        );
    }

    #[test]
    fn the_fingerprint_covers_every_merged_snapshot() {
        let scan = scan(vec![snapshot("root", 412), snapshot("root", 413)]);
        let one = Plan::from_selection(&scan, &ids(&[0]), &[]).unwrap();
        let both = Plan::from_selection(&scan, &ids(&[0, 1]), &[]).unwrap();
        assert_ne!(one.fingerprint(), both.fingerprint());
    }

    #[test]
    fn an_unavailable_snapshot_is_refused() {
        let pinned = Item {
            unavailable: Some("This is the snapshot you are running."),
            ..snapshot("root", 413)
        };
        let scan = scan(vec![snapshot("root", 412), pinned]);
        assert_eq!(
            Plan::from_selection(&scan, &ids(&[0, 1]), &[]),
            Err(PlanError::Unavailable { item: ItemId(1) })
        );
        assert!(Plan::from_selection(&scan, &ids(&[0]), &[]).is_ok());
    }

    #[test]
    fn identical_paccache_trims_still_merge_by_command() {
        let trim = |path: &str, keep| {
            item(
                path,
                Category::PackageCaches,
                100,
                privileged(PrivilegedOp::PaccacheTrim {
                    keep,
                    keep_uninstalled: 0,
                }),
            )
        };
        let same = scan(vec![
            trim("/var/cache/pacman/pkg", 2),
            trim("/var/cache/pacman/aur", 2),
        ]);
        let plan = plan_all(&same);
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        assert_eq!(step.item_ids(), ids(&[0, 1]));

        let different = scan(vec![
            trim("/var/cache/pacman/pkg", 2),
            trim("/var/cache/pacman/aur", 3),
        ]);
        assert_eq!(plan_all(&different).steps().len(), 2);
    }

    #[test]
    fn duplicate_rm_fallbacks_are_refused() {
        let scan = scan(vec![
            item(
                "/home/ana/p/target",
                Category::BuildArtifacts,
                10,
                tree("/home/ana/p/target"),
            ),
            item(
                "/home/ana/.cache/uv",
                Category::PackageCaches,
                100,
                tool(UV_CLEAN),
            ),
            item(
                "/home/ana/p/target",
                Category::LargeFilesGames,
                10,
                tree("/home/ana/p/target"),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&scan, &ids(&[2, 1, 0]), &[]),
            Err(PlanError::DuplicateCommand {
                first: ItemId(0),
                second: ItemId(2),
            })
        );
    }

    #[test]
    fn depends_on_never_points_forward_or_from_user_to_gate() {
        let plan = plan_all(&mixed_scan());
        for step in plan.steps() {
            for dep in step.depends_on() {
                assert!(dep < &step.id(), "{step:?}");
                let target = &plan.steps()[(dep.get() - 1) as usize];
                assert!(step.needs_root() || !target.needs_root(), "{step:?}");
            }
        }
    }

    #[test]
    fn an_empty_selection_is_refused() {
        assert_eq!(
            Plan::from_selection(&mixed_scan(), &[], &[]),
            Err(PlanError::EmptySelection)
        );
    }

    #[test]
    fn an_unusable_scan_context_is_refused() {
        let mounts = ["/", "/home", "/mnt/data"];
        let context = |home: &str, mounts: &[&str]| {
            ScanResult::new(
                PathBuf::from(home),
                mounts.iter().map(PathBuf::from).collect(),
                vec![item(
                    "/home/ana/p/target",
                    Category::BuildArtifacts,
                    10,
                    tree("/home/ana/p/target"),
                )],
            )
        };
        let rows: [(&str, &[&str], ScanContextError); 6] = [
            ("", &mounts, ScanContextError::HomeNotAbsolute),
            ("home/ana", &mounts, ScanContextError::HomeNotAbsolute),
            ("/", &mounts, ScanContextError::HomeIsRoot),
            (
                "/home/ana/../bob",
                &mounts,
                ScanContextError::HomeHasParentComponent,
            ),
            (HOME, &[], ScanContextError::NoMountPoints),
            (
                HOME,
                &["/", "mnt/data"],
                ScanContextError::MountPointNotAbsolute,
            ),
        ];
        for (home, mounts, error) in rows {
            let scan = context(home, mounts);
            assert_eq!(
                Plan::from_selection(&scan, &ids(&[0]), &[]),
                Err(PlanError::InvalidScanContext(error)),
                "{home:?} {mounts:?}"
            );
            // The context is checked before the selection is read.
            assert_eq!(
                Plan::from_selection(&scan, &[], &[]),
                Err(PlanError::InvalidScanContext(error))
            );
        }
        assert!(Plan::from_selection(&context(HOME, &mounts), &ids(&[0]), &[]).is_ok());
    }

    #[test]
    fn an_unvalidated_privileged_op_is_refused() {
        let scan = scan(vec![
            item(
                "/home/ana/p/target",
                Category::BuildArtifacts,
                10,
                tree("/home/ana/p/target"),
            ),
            item(
                "/.snapshots",
                Category::Snapshots,
                100,
                privileged(PrivilegedOp::SnapperDelete {
                    config: "root".into(),
                    ids: vec![0],
                }),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&scan, &ids(&[0, 1]), &[]),
            Err(PlanError::InvalidOp {
                item: ItemId(1),
                error: OpError::SnapshotIdZero,
            })
        );
    }

    #[test]
    fn a_shell_string_argv_is_refused() {
        let refused: &[&[&str]] = &[
            &["sh", "-c", "rm -rf ~"],
            &["/bin/bash", "-c", "rm -rf ~"],
            &["env", "rm", "-rf", "/x"],
            &["find", "/x", "-exec", "rm", "{}", ";"],
            &["uv cache clean"],
            &["uv", "cache", "clean", "$(rm -rf ~)"],
            &["uv", "cache", "clean", "`rm -rf ~`"],
            &["uv", "cache", "clean;rm"],
            &["uv", "cache", "clean|rm"],
            &["uv", "cache", "clean&&rm"],
            &["uv", "cache", "clean>/x"],
            &["watch", "rm -rf ~"],
            &["script", "-qc", "rm -rf ~"],
            &["systemd-run", "--user", "rm", "-rf", "/home/ana"],
            &["systemd-run", "rm", "-rf", "/home/ana"],
            &["python3", "-c", "__import__('shutil').rmtree('/home/ana')"],
            &["perl", "-e", "x"],
            &["node", "-e", "x"],
            &["awk", "BEGIN{}"],
            &["/usr/bin/env", "rm"],
        ];
        for argv in refused {
            let scan = scan(vec![
                item(
                    "/home/ana/p/target",
                    Category::BuildArtifacts,
                    10,
                    tree("/home/ana/p/target"),
                ),
                item(
                    "/home/ana/.cache/x",
                    Category::PackageCaches,
                    10,
                    tool(argv),
                ),
            ]);
            assert_eq!(
                Plan::from_selection(&scan, &ids(&[0, 1]), &[]),
                Err(PlanError::ShellString {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
        let scan = scan(vec![item(
            "/home/ana/.cache/x",
            Category::PackageCaches,
            10,
            tool(&[]),
        )]);
        assert_eq!(
            Plan::from_selection(&scan, &ids(&[0]), &[]),
            Err(PlanError::EmptyArgv { item: ItemId(0) })
        );
    }

    #[test]
    fn a_program_off_the_allowlist_is_refused() {
        let refused: &[&[&str]] = &[
            &["cargo", "run"],
            &["cargo", "install", "x"],
            &["uv", "run", "python", "-c", "x"],
            &["uvx", "x"],
            &["gio", "remove", "/home/ana"],
            &["gio", "trash", "/home/ana/Documents"],
            &["gio", "trash", "-f", "/home/ana"],
            &["gio", "trash", "--empty", "/home/ana"],
            &["npm", "cache", "clean"],
            &["npm", "cache", "verify"],
            &["pnpm", "store", "status"],
            &["yarn", "cache", "list"],
            &["bun", "pm", "cache"],
            &["uv", "cache", "prune"],
            // A bare `uv cache clean` lets config files and the environment
            // pick the cache it removes (D67).
            &["uv", "cache", "clean"],
            &[
                "cargo",
                "clean",
                "--manifest-path",
                "/home/ana/p/Cargo.toml",
                "--target-dir",
                "/home/ana/p/target",
                "--config",
                "build.build-dir=/home/ana",
            ],
            &["cargo", "clean", "--target-dir", "/home/ana/p/target"],
            &[
                "cargo",
                "clean",
                "--manifest-path=/home/ana/p/Cargo.toml",
                "--target-dir",
                "/home/ana/p/target",
                "--manifest-path=/home/ana/q/Cargo.toml",
            ],
            // Without its build dir pinned, `cargo clean` also removes the
            // one a config file or the environment names (D93, D194).
            &[
                "cargo",
                "clean",
                "--manifest-path",
                "/home/ana/p/Cargo.toml",
                "--target-dir",
                "/home/ana/p/target",
            ],
            // Pinned elsewhere than the target dir.
            &[
                "cargo",
                "clean",
                "--manifest-path",
                "/home/ana/p/Cargo.toml",
                "--target-dir",
                "/home/ana/p/target",
                "--config",
                r#"build.build-dir="/home/ana/shared""#,
            ],
            // A config file, or another key, in place of the pin.
            &[
                "cargo",
                "clean",
                "--manifest-path",
                "/home/ana/p/Cargo.toml",
                "--target-dir",
                "/home/ana/p/target",
                "--config",
                "/home/ana/evil.toml",
            ],
            &[
                "cargo",
                "clean",
                "--manifest-path",
                "/home/ana/p/Cargo.toml",
                "--target-dir",
                "/home/ana/p/target",
                "--config",
                r#"build.target-dir="/home/ana/p/target""#,
            ],
            // A second `--config`, even a matching one, or one left without
            // its value.
            &[
                "cargo",
                "clean",
                "--manifest-path",
                "/home/ana/p/Cargo.toml",
                "--target-dir",
                "/home/ana/p/target",
                "--config",
                r#"build.build-dir="/home/ana/p/target""#,
                "--config",
                r#"build.build-dir="/home/ana/p/target""#,
            ],
            &[
                "cargo",
                "clean",
                "--manifest-path",
                "/home/ana/p/Cargo.toml",
                "--target-dir",
                "/home/ana/p/target",
                "--config",
            ],
            &["uv", "cache", "clean", "--config-file", "/tmp/uv.toml"],
            &["uv", "cache", "clean", "--directory", "/home/ana/evil"],
            &[
                "uv",
                "cache",
                "clean",
                "--cache-dir",
                "/home/ana/.cache/uv",
                "--offline",
            ],
            &["mytool", "--clean"],
            &[
                "/home/ana/.local/bin/rm",
                "-rf",
                "--one-file-system",
                "--",
                "/home/ana/.cache/x",
            ],
            // GNU `rm` permutes its arguments, so an operand before `--` is
            // removed too; the rm row admits nothing there (D65).
            &[
                "rm",
                "-rf",
                "--one-file-system",
                "/home/ana",
                "--",
                "/home/ana/.cache/x",
            ],
            &[
                "rm",
                "-rf",
                "--one-file-system",
                "/mnt/data",
                "--",
                "/home/ana/.cache/x",
            ],
            &[
                "rm",
                "-rf",
                "--one-file-system",
                "relative",
                "--",
                "/home/ana/.cache/x",
            ],
            &["rm", "-rf", "/home/ana/x"],
            &["rm", "-rf", "--one-file-system", "--"],
            &["rm", "-rf", "--"],
            &["rm", "-rf"],
            &["rm", "-rf", "--", "/home/ana/.cache/x"],
            &["/usr/bin/rm", "-rf", "/home/ana/.cache/x"],
            // The find row is `find <start>… -xdev -mindepth 1 -delete`, so
            // nothing can follow a symlink or write a file (D66).
            &[
                "find",
                "/home/ana/.local/share/Trash/files",
                "-xdev",
                "-follow",
                "-mindepth",
                "1",
                "-delete",
            ],
            &[
                "find",
                "/home/ana/.local/share/Trash/files",
                "-xdev",
                "-fprint",
                "/home/ana/.bashrc",
            ],
            &[
                "find",
                "/home/ana/.local/share/Trash/files",
                "-xdev",
                "-fprint0",
                "/home/ana/.bashrc",
            ],
            &[
                "find",
                "/home/ana/.local/share/Trash/files",
                "-xdev",
                "-fprintf",
                "/home/ana/.ssh/authorized_keys",
                "x",
            ],
            &[
                "find",
                "/home/ana/.local/share/Trash/files",
                "-xdev",
                "-fls",
                "/home/ana/Documents/thesis.tex",
            ],
            &[
                "find",
                "/home/ana/.cache/x",
                "-xdev",
                "-files0-from",
                "/tmp/l",
                "-delete",
            ],
            &[
                "find",
                "-L",
                "/home/ana/.cache/x",
                "-xdev",
                "-mindepth",
                "1",
                "-delete",
            ],
            &[
                "find",
                "/home/ana/.cache/x",
                "-mount",
                "-mindepth",
                "1",
                "-delete",
            ],
            &[
                "find",
                "/home/ana/.cache/x",
                "-xdev",
                "-type",
                "f",
                "-delete",
            ],
            &[
                "find",
                "/home/ana/.cache/x",
                "!",
                "-xdev",
                "-mindepth",
                "1",
                "-delete",
            ],
            &["find", "-xdev", "-mindepth", "1", "-delete"],
        ];
        for argv in refused {
            assert_eq!(
                plan_with(tool(argv)),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
    }

    const STABLE: &str = "stable-x86_64-unknown-linux-gnu";

    /// The four toolchain uninstalls, each with the directory it removes.
    fn uninstalls() -> [(Vec<&'static str>, String); 4] {
        [
            (
                vec!["rustup", "toolchain", "uninstall", STABLE],
                format!("{HOME}/.rustup/toolchains/{STABLE}"),
            ),
            (
                vec!["mise", "uninstall", "node@20.11.0"],
                format!("{HOME}/.local/share/mise/installs/node/20.11.0"),
            ),
            (
                vec!["asdf", "uninstall", "nodejs", "20.11.0"],
                format!("{HOME}/.asdf/installs/nodejs/20.11.0"),
            ),
            (
                vec!["pyenv", "uninstall", "-f", "3.11.9"],
                format!("{HOME}/.pyenv/versions/3.11.9"),
            ),
        ]
    }

    /// What `from_selection` gives for one Item at `path` cleaned by `clean`.
    fn plan_at(path: &str, clean: CleanMethod) -> Result<Plan, PlanError> {
        let scan = scan(vec![item(path, Category::PackageCaches, 10, clean)]);
        Plan::from_selection(&scan, &ids(&[0]), &[])
    }

    fn unlisted_at(path: &str, argv: &[&str]) {
        assert_eq!(
            plan_at(path, go_clean(argv, path)),
            Err(PlanError::UnlistedProgram {
                item: ItemId(0),
                argv: argv.iter().map(|a| a.to_string()).collect(),
            }),
            "{argv:?}"
        );
    }

    #[test]
    fn a_toolchain_uninstall_plans_only_at_the_directory_it_names() {
        for (argv, path) in uninstalls() {
            let plan = plan_at(&path, go_clean(&argv, &path)).expect("plans");
            let [step] = plan.steps() else {
                panic!("one Step: {:?}", plan.steps());
            };
            assert_eq!(
                step.kind(),
                &StepKind::UserCommand {
                    argv: argv.iter().map(|a| a.to_string()).collect()
                }
            );
            assert_eq!(step.display(), format!("{}  # {path}", argv.join(" ")));
            assert_eq!(step.item_paths(), [PathBuf::from(&path)]);
            assert!(!step.needs_root());

            let system = format!("/usr/bin/{}", argv[0]);
            let by_path: Vec<&str> = [system.as_str()]
                .into_iter()
                .chain(argv[1..].iter().copied())
                .collect();
            assert!(plan_at(&path, go_clean(&by_path, &path)).is_ok());

            // Bare, it shows no tree.
            assert_eq!(
                plan_at(&path, tool(&argv)),
                Err(PlanError::UnsafeRemovePath {
                    item: ItemId(0),
                    path: String::new(),
                    reason: UnsafePath::MissingOperand,
                })
            );
            // Beside another path, or on an Item at another path.
            let other = format!("{path}0");
            for (at, shown) in [(&other, &other), (&path, &other), (&other, &path)] {
                let clean = go_clean(&argv, shown);
                assert_eq!(
                    plan_at(at, clean.clone()),
                    Err(PlanError::ItemOutsideStep {
                        item: ItemId(0),
                        step_display: clean.display(),
                    }),
                    "{argv:?} at {at}, shown {shown}"
                );
            }
        }
    }

    #[test]
    fn a_toolchain_uninstall_takes_no_other_argument_or_program() {
        for (argv, path) in uninstalls() {
            for extra in ["--all", "-y", "", "3.12.0", "go@1.22.0", path.as_str()] {
                let longer: Vec<&str> = argv.iter().copied().chain([extra]).collect();
                unlisted_at(&path, &longer);
                let mut before = argv.clone();
                before.insert(argv.len() - 1, extra);
                unlisted_at(&path, &before);
            }
            unlisted_at(&path, &argv[..argv.len() - 1]);
            for name in ["", "-x"] {
                let mut unsafe_name = argv.clone();
                unsafe_name[argv.len() - 1] = name;
                unlisted_at(&path, &unsafe_name);
            }
            let elsewhere = format!("/home/ana/.local/bin/{}", argv[0]);
            let mut other_program = argv.clone();
            other_program[0] = &elsewhere;
            unlisted_at(&path, &other_program);
        }
        let node = "/home/ana/.local/share/mise/installs/node/20.11.0";
        for spec in [
            "node",
            "@20.11.0",
            "node@",
            "node@20@11",
            "node@-1",
            "-n@20",
        ] {
            unlisted_at(node, &["mise", "uninstall", spec]);
        }
        unlisted_at(node, &["mise", "unuse", "node@20.11.0"]);
        unlisted_at(node, &["pyenv", "uninstall", "3.11.9"]);
        unlisted_at(node, &["rustup", "self", "uninstall"]);
    }

    #[test]
    fn a_name_the_manager_reads_as_another_version_is_refused() {
        let stable = format!("{HOME}/.rustup/toolchains/stable");
        let nodejs = format!("{HOME}/.local/share/mise/installs/nodejs/20.11.0");
        for (argv, path) in [
            (&["rustup", "toolchain", "uninstall", "stable"][..], stable),
            (&["mise", "uninstall", "nodejs@20.11.0"], nodejs),
        ] {
            assert!(
                matches!(
                    plan_at(&path, go_clean(argv, &path)),
                    Err(PlanError::ItemOutsideStep { .. })
                ),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn a_toolchain_uninstall_overlapping_another_removal_is_refused() {
        for (argv, path) in uninstalls() {
            let inner = format!("{path}/lib");
            let scan = scan(vec![
                item(&path, Category::PackageCaches, 10, go_clean(&argv, &path)),
                item(&inner, Category::PackageCaches, 10, tree(&inner)),
            ]);
            assert_eq!(
                Plan::from_selection(&scan, &ids(&[0, 1]), &[]),
                Err(PlanError::OverlappingRemoval {
                    outer: ItemId(0),
                    inner: ItemId(1),
                })
            );
        }
    }

    #[test]
    fn a_podman_prune_is_listed_only_as_the_detector_emits_it() {
        let storage = "/home/ana/.local/share/containers/storage";
        let prunes: [&[&str]; 4] = [
            &["image", "prune", "-f"],
            &["image", "prune", "-a", "-f"],
            &["container", "prune", "-f"],
            &["volume", "prune", "-f"],
        ];
        let argv = |program, args: &[&'static str]| -> Vec<&'static str> {
            [program].into_iter().chain(args.iter().copied()).collect()
        };
        for args in prunes {
            let listed = argv("/usr/bin/podman", args);
            assert!(plan_at(storage, tool(&listed)).is_ok(), "{listed:?}");
            for extra in [
                "--external",
                "--build-cache",
                "--filter=until=1h",
                "-a",
                "x",
            ] {
                let mut longer = listed.clone();
                longer.push(extra);
                unlisted_at(storage, &longer);
            }
            for global in ["--remote", "--url=ssh://host", "--root=/home/ana"] {
                let mut moved = listed.clone();
                moved.insert(1, global);
                unlisted_at(storage, &moved);
            }
            unlisted_at(storage, &argv("/usr/local/bin/podman", args));
        }
        for args in [
            &["system", "prune", "-f"][..],
            &["system", "reset", "-f"],
            &["image", "prune"],
            &["pod", "prune", "-f"],
            &[],
        ] {
            unlisted_at(storage, &argv("/usr/bin/podman", args));
        }
    }

    #[test]
    fn a_virsh_vol_delete_is_listed_only_for_the_items_own_session_volume() {
        const VIRSH: [&str; 4] = [
            "/usr/bin/virsh",
            "--connect",
            "qemu:///session",
            "vol-delete",
        ];
        let image = "/home/ana/.local/share/libvirt/images/win 11.qcow2";
        let with = |rest: &[&'static str]| -> Vec<&'static str> {
            VIRSH.into_iter().chain(rest.iter().copied()).collect()
        };
        let plan = plan_at(image, tool(&with(&[image]))).expect("plans");
        assert_eq!(plan.steps()[0].removed_operands(), [PathBuf::from(image)]);

        for rest in [
            &[][..],
            &[""],
            &["--pool"],
            &[image, "--delete-snapshots"],
            &["--pool", "default", image],
            &[image, "/home/ana/.local/share/libvirt/images/b.qcow2"],
        ] {
            unlisted_at(image, &with(rest));
        }
        for argv in [
            ["virsh", "--connect", "qemu:///system", "vol-delete", image],
            ["virsh", "-c", "qemu:///session", "vol-delete", image],
            ["virsh", "--connect", "qemu:///session", "vol-wipe", image],
            [
                "/opt/virsh",
                "--connect",
                "qemu:///session",
                "vol-delete",
                image,
            ],
        ] {
            unlisted_at(image, &argv);
        }
        // `sudo` is refused before the allowlist is read.
        assert!(matches!(
            plan_at(
                image,
                tool(&[
                    "sudo",
                    "virsh",
                    "--connect",
                    "qemu:///session",
                    "vol-delete",
                    image
                ])
            ),
            Err(PlanError::ShellString { .. })
        ));
        for (path, reason) in [
            ("win.qcow2", UnsafePath::Relative),
            (HOME, UnsafePath::Home),
            ("/mnt/data", UnsafePath::MountRoot),
            ("/home/ana/../bea/x", UnsafePath::ParentComponent),
            ("/home/ana//x", UnsafePath::NotCanonical),
        ] {
            assert_eq!(
                plan_at(image, tool(&with(&[path]))),
                Err(PlanError::UnsafeRemovePath {
                    item: ItemId(0),
                    path: path.to_string(),
                    reason,
                })
            );
        }
        // Another volume than the Item shows.
        assert!(matches!(
            plan_at(image, tool(&with(&["/home/ana/other.qcow2"]))),
            Err(PlanError::ItemOutsideStep { .. })
        ));
        // The same file, also offered as a plain removal.
        let scan = scan(vec![
            item(image, Category::Containers, 10, tool(&with(&[image]))),
            item(image, Category::BuildArtifacts, 10, tree(image)),
        ]);
        assert!(matches!(
            Plan::from_selection(&scan, &ids(&[0, 1]), &[]),
            Err(PlanError::OverlappingRemoval { .. })
        ));
    }

    fn go_clean(argv: &[&str], path: &str) -> CleanMethod {
        CleanMethod::ToolCommandAt {
            argv: argv.iter().map(|a| a.to_string()).collect(),
            path: PathBuf::from(path),
        }
    }

    fn read_only_tree(path: &str) -> CleanMethod {
        CleanMethod::RemoveReadOnlyTree {
            path: PathBuf::from(path),
        }
    }

    #[test]
    fn go_clean_plans_only_as_shown_at_its_reported_cache() {
        for flag in ["-cache", "-modcache"] {
            let plan = plan_with(go_clean(&["go", "clean", flag], "/home/ana/.cache/x"));
            let plan = plan.expect("go clean at its cache plans");
            let step = plan
                .steps()
                .iter()
                .find(|s| s.item_paths() == [PathBuf::from("/home/ana/.cache/x")])
                .expect("the go Step");
            assert_eq!(
                step.kind(),
                &StepKind::UserCommand {
                    argv: ["go", "clean", flag].map(String::from).to_vec()
                }
            );
            assert_eq!(
                step.display(),
                format!("go clean {flag}  # /home/ana/.cache/x")
            );
            assert!(!step.needs_root());
            // An extra argument could widen or move what go removes.
            for extra in ["-n", "-i", "-r", "-x", "./...", "/home/ana/.cache/x"] {
                let argv = ["go", "clean", flag, extra];
                assert_eq!(
                    plan_with(go_clean(&argv, "/home/ana/.cache/x")),
                    Err(PlanError::UnlistedProgram {
                        item: ItemId(1),
                        argv: argv.map(String::from).to_vec(),
                    }),
                    "{argv:?}"
                );
            }
            // Its reported cache passes the remove-path refusals.
            assert_eq!(
                plan_with(go_clean(&["go", "clean", flag], HOME)),
                unsafe_path(HOME, UnsafePath::Home)
            );
            assert_eq!(
                plan_with(go_clean(&["go", "clean", flag], "/mnt/data")),
                unsafe_path("/mnt/data", UnsafePath::MountRoot)
            );
            assert_eq!(
                plan_with(go_clean(&["go", "clean", flag], "go/pkg/mod")),
                unsafe_path("go/pkg/mod", UnsafePath::Relative)
            );
            // Bare, it names no tree, so go would pick the cache it removes.
            assert_eq!(
                plan_with(tool(&["go", "clean", flag])),
                unsafe_path("", UnsafePath::MissingOperand)
            );
        }
        for argv in [&["go", "clean"][..], &["go", "clean", "-testcache"]] {
            assert_eq!(
                plan_with(go_clean(argv, "/home/ana/.cache/x")),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn dotnet_and_ccache_plan_only_as_shown_at_their_reported_cache() {
        let path = "/home/ana/.cache/x";
        let cases: [&[&str]; 2] = [
            &["dotnet", "nuget", "locals", "global-packages", "--clear"],
            &["ccache", "-C"],
        ];
        for argv in cases {
            let plan = plan_with(go_clean(argv, path)).expect("the tool at its cache plans");
            let step = plan
                .steps()
                .iter()
                .find(|s| s.item_paths() == [PathBuf::from(path)])
                .expect("the tool Step");
            assert_eq!(
                step.kind(),
                &StepKind::UserCommand {
                    argv: argv.iter().map(|a| a.to_string()).collect()
                }
            );
            assert_eq!(step.display(), format!("{}  # {path}", argv.join(" ")));
            assert!(!step.needs_root());
            // An extra argument could widen or move what the tool removes.
            for extra in ["--force", "-v", path] {
                let longer: Vec<&str> = argv.iter().copied().chain([extra]).collect();
                assert_eq!(
                    plan_with(go_clean(&longer, path)),
                    Err(PlanError::UnlistedProgram {
                        item: ItemId(1),
                        argv: longer.iter().map(|a| a.to_string()).collect(),
                    }),
                    "{longer:?}"
                );
            }
            assert_eq!(
                plan_with(go_clean(argv, HOME)),
                unsafe_path(HOME, UnsafePath::Home)
            );
            // Bare, it names no tree, so the tool would pick what it removes.
            assert_eq!(
                plan_with(tool(argv)),
                unsafe_path("", UnsafePath::MissingOperand)
            );
        }
        // `all` also clears caches the Item never shows.
        for argv in [
            &["dotnet", "nuget", "locals", "all", "--clear"][..],
            &["ccache", "-c"],
            &["ccache"],
        ] {
            assert_eq!(
                plan_with(go_clean(argv, "/home/ana/.cache/x")),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn gem_composer_and_dart_plan_only_as_shown_at_their_reported_cache() {
        let path = "/home/ana/.cache/x";
        for argv in [
            &["gem", "cleanup", "--user-install"][..],
            &["composer", "clear-cache"],
            &["dart", "pub", "cache", "clean", "-f"],
        ] {
            let plan =
                plan_with(go_clean(argv, path)).expect("the tool command at its cache plans");
            let step = plan
                .steps()
                .iter()
                .find(|s| s.item_paths() == [PathBuf::from(path)])
                .expect("the tool Step");
            assert_eq!(
                step.kind(),
                &StepKind::UserCommand {
                    argv: argv.iter().map(|a| a.to_string()).collect()
                }
            );
            assert_eq!(step.display(), format!("{}  # {path}", argv.join(" ")));
            assert!(!step.needs_root());
            // An extra argument could widen or move what the tool removes.
            for extra in ["--dry-run", "-v", path] {
                let longer: Vec<&str> = argv.iter().copied().chain([extra]).collect();
                assert_eq!(
                    plan_with(go_clean(&longer, path)),
                    Err(PlanError::UnlistedProgram {
                        item: ItemId(1),
                        argv: longer.iter().map(|a| a.to_string()).collect(),
                    }),
                    "{longer:?}"
                );
            }
            // Its reported cache passes the remove-path refusals.
            assert_eq!(
                plan_with(go_clean(argv, HOME)),
                unsafe_path(HOME, UnsafePath::Home)
            );
            // Bare, it names no tree, so the tool would pick what it removes.
            assert_eq!(
                plan_with(tool(argv)),
                unsafe_path("", UnsafePath::MissingOperand)
            );
        }
        // Without the pinning flag, or with another subcommand, nothing is
        // listed.
        for argv in [
            &["gem", "cleanup"][..],
            &["gem", "uninstall", "--all"],
            &["composer", "clearcache"],
            &["dart", "pub", "cache", "clean"],
            &["dart", "pub", "cache", "repair"],
        ] {
            assert_eq!(
                plan_with(go_clean(argv, path)),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn a_tool_command_at_still_checks_the_trees_its_argv_names() {
        let rm = ["rm", "-rf", "--one-file-system", "--", HOME];
        assert_eq!(
            plan_with(go_clean(&rm, "/home/ana/.cache/x")),
            unsafe_path(HOME, UnsafePath::Home)
        );
    }

    #[test]
    fn a_read_only_tree_is_one_step_that_makes_it_writable_then_removes_it() {
        let path = "/home/ana/go/pkg/mod";
        let scan = scan(vec![item(
            path,
            Category::PackageCaches,
            10,
            read_only_tree(path),
        )]);
        let plan = Plan::from_selection(&scan, &ids(&[0]), &[]).expect("plans");
        let [step] = plan.steps() else {
            panic!("one Step: {:?}", plan.steps());
        };
        assert_eq!(
            step.kind(),
            &StepKind::UserCommands {
                argvs: vec![
                    ["chmod", "-R", "u+w", "--", path]
                        .map(String::from)
                        .to_vec(),
                    ["rm", "-rf", "--one-file-system", "--", path]
                        .map(String::from)
                        .to_vec(),
                ]
            }
        );
        assert_eq!(
            step.display(),
            format!("chmod -R u+w -- {path} && rm -rf --one-file-system -- {path}")
        );
        assert!(!step.needs_root());
        assert_eq!(step.removed_operands(), [PathBuf::from(path)]);
        assert_eq!(
            plan.dry_run(),
            [format!(
                "1. chmod -R u+w -- {path} && rm -rf --one-file-system -- {path}"
            )]
        );
        assert_eq!(
            serde_json::to_value(step.kind()).unwrap()["kind"],
            "user-commands"
        );
    }

    #[test]
    fn a_read_only_tree_at_home_or_a_mount_root_is_refused() {
        assert_eq!(
            plan_with(read_only_tree(HOME)),
            unsafe_path(HOME, UnsafePath::Home)
        );
        assert_eq!(
            plan_with(read_only_tree("/mnt/data")),
            unsafe_path("/mnt/data", UnsafePath::MountRoot)
        );
        assert_eq!(
            plan_with(read_only_tree("/home/ana/../bea")),
            unsafe_path("/home/ana/../bea", UnsafePath::ParentComponent)
        );
    }

    #[test]
    fn chmod_plans_only_after_its_pinned_prefix_and_with_a_safe_operand() {
        assert!(plan_with(tool(&["chmod", "-R", "u+w", "--", "/home/ana/.cache/x"])).is_ok());
        let refused: &[&[&str]] = &[
            &["chmod", "-R", "u+w", "--"],
            &["chmod", "-R", "u+w", "/home/ana/.cache/x"],
            &["chmod", "-R", "777", "--", "/home/ana/.cache/x"],
            &["chmod", "u+w", "--", "/home/ana/.cache/x"],
        ];
        for argv in refused {
            assert_eq!(
                plan_with(tool(argv)),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
        assert_eq!(
            plan_with(tool(&["chmod", "-R", "u+w", "--", HOME])),
            unsafe_path(HOME, UnsafePath::Home)
        );
        assert_eq!(
            plan_with(tool(&["chmod", "-R", "u+w", "--", "/"])),
            unsafe_path("/", UnsafePath::Root)
        );
    }

    #[test]
    fn pip_cache_purge_plans_only_with_its_cache_pinned() {
        assert!(plan_with(tool(PIP_PURGE)).is_ok());
        let pip = ["pip", "cache", "purge", "--cache-dir=/home/ana/.cache/pip"];
        assert!(plan_with(tool(&pip)).is_ok());
        let refused: &[&[&str]] = &[
            // A bare `pip cache purge` lets config files and the environment
            // pick the cache it removes (D67).
            &["pip", "cache", "purge"],
            &[
                "pip",
                "cache",
                "remove",
                "x",
                "--cache-dir",
                "/home/ana/.cache/pip",
            ],
            &["pip", "install", "x"],
            // The pin must follow `cache purge`, as the row's flags do.
            &["pip", "--cache-dir=/home/ana/.cache/pip", "cache", "purge"],
            &[
                "pip",
                "cache",
                "purge",
                "--cache-dir",
                "/home/ana/.cache/pip",
                "--isolated",
            ],
        ];
        for argv in refused {
            assert_eq!(
                plan_with(tool(argv)),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
        assert_eq!(
            plan_with(tool(&["pip", "cache", "purge", "--cache-dir", HOME])),
            unsafe_path(HOME, UnsafePath::Home)
        );
        assert_eq!(
            plan_with(tool(&["pip", "cache", "purge", "--cache-dir"])),
            unsafe_path("", UnsafePath::MissingOperand)
        );
    }

    #[test]
    fn a_pip_step_overlapping_an_rm_step_is_refused() {
        // An `rm` over the pip cache, then one inside it: either way round,
        // the pip `--cache-dir` is the tree checked against the `rm` operand.
        let outer_rm = scan(vec![
            item(
                "/home/ana/.cache/pip",
                Category::PackageCaches,
                10,
                tool(PIP_PURGE),
            ),
            item(
                "/home/ana/.cache",
                Category::PackageCaches,
                20,
                tree("/home/ana/.cache"),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&outer_rm, &ids(&[0, 1]), &[]),
            Err(PlanError::OverlappingRemoval {
                outer: ItemId(1),
                inner: ItemId(0),
            })
        );
        let inner_rm = scan(vec![
            item(
                "/home/ana/.cache/pip/http",
                Category::PackageCaches,
                10,
                tool(&[
                    "rm",
                    "-rf",
                    "--one-file-system",
                    "--",
                    "/home/ana/.cache/pip/http",
                ]),
            ),
            item(
                "/home/ana/.cache/pip",
                Category::PackageCaches,
                20,
                tool(PIP_PURGE),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&inner_rm, &ids(&[0, 1]), &[]),
            Err(PlanError::OverlappingRemoval {
                outer: ItemId(1),
                inner: ItemId(0),
            })
        );
        // A sibling `rm` does not overlap.
        let sibling = scan(vec![
            item(
                "/home/ana/.cache/pip",
                Category::PackageCaches,
                10,
                tool(PIP_PURGE),
            ),
            item(
                "/home/ana/.cache/x",
                Category::PackageCaches,
                20,
                tree("/home/ana/.cache/x"),
            ),
        ]);
        assert!(Plan::from_selection(&sibling, &ids(&[0, 1]), &[]).is_ok());
    }

    /// The Trash detector's own clean method for a Trash holding `files/`
    /// and `info/`, on a host with `commands`.
    fn trash_clean(commands: &[&str]) -> CleanMethod {
        use crate::detectors::{trash, Candidate};
        use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, ProjectContext};

        let dir = DirEvidence {
            path: PathBuf::from("/home/ana/.local/share/Trash"),
            entries: ["files", "info"]
                .map(|name| Entry {
                    name: name.to_string(),
                    kind: EntryKind::Dir,
                })
                .to_vec(),
            ..DirEvidence::default()
        };
        let host = HostContext {
            commands: commands.iter().map(|c| c.to_string()).collect(),
            ..HostContext::default()
        };
        (trash::DETECTOR.clean)(&Candidate {
            dir: &dir,
            parent: None,
            grandparent: None,
            project: &ProjectContext::default(),
            home: std::path::Path::new(HOME),
            host: &host,
        })
    }

    #[test]
    fn no_real_clean_method_trips_a_refusal() {
        let ops = vec![
            PrivilegedOp::PaccacheTrim {
                keep: 2,
                keep_uninstalled: 1,
            },
            PrivilegedOp::JournalVacuum {
                max_size_bytes: 1 << 29,
            },
            PrivilegedOp::RemoveOrphans {
                packages: vec!["lib32-gcc-libs".into(), "gtk+".into(), "foo@1.2_x".into()],
            },
            PrivilegedOp::FlatpakUninstallUnused,
            PrivilegedOp::CoredumpClean,
            PrivilegedOp::SnapperDelete {
                config: "root".into(),
                ids: vec![12, 13],
            },
            PrivilegedOp::DockerPrune { all: true },
        ];
        // Fails to compile when a variant is added, so it joins the list.
        for op in &ops {
            match op {
                PrivilegedOp::PaccacheTrim { .. }
                | PrivilegedOp::JournalVacuum { .. }
                | PrivilegedOp::RemoveOrphans { .. }
                | PrivilegedOp::FlatpakUninstallUnused
                | PrivilegedOp::CoredumpClean
                | PrivilegedOp::SnapperDelete { .. }
                | PrivilegedOp::DockerPrune { .. } => {}
                // Query ops only read, so no clean method uses them.
                PrivilegedOp::SnapshotList | PrivilegedOp::QgroupShow => {}
            }
        }
        let gio = trash_clean(&["gio"]);
        assert_eq!(gio.display(), "gio trash --empty");
        let find = trash_clean(&[]);
        assert!(find
            .display()
            .starts_with("find /home/ana/.local/share/Trash/files "));
        assert!(find.display().ends_with(" -delete"));

        let mut items: Vec<Item> = ops
            .into_iter()
            .map(|op| item("/var/lib/x", Category::SystemApps, 10, privileged(op)))
            .collect();
        items.push(item(
            "/home/ana/.local/share/Trash",
            Category::SystemApps,
            10,
            gio,
        ));
        items.push(item(
            "/home/ana/.local/share/Trash",
            Category::SystemApps,
            10,
            find,
        ));
        items.push(item(
            "/home/ana/p/target",
            Category::BuildArtifacts,
            10,
            cargo_clean("/home/ana/p"),
        ));
        items.push(item(
            "/home/ana/.cache/uv",
            Category::PackageCaches,
            10,
            tool(UV_CLEAN),
        ));
        items.push(item(
            "/home/ana/.cache/pip",
            Category::PackageCaches,
            10,
            tool(PIP_PURGE),
        ));
        let scan = scan(items);
        for (id, item) in scan.items() {
            assert!(
                Plan::from_selection(&scan, &[id], &[]).is_ok(),
                "{:?}",
                item.clean
            );
        }
        assert_eq!(plan_all(&scan).steps().len(), 12);
    }

    /// What `from_selection` gives for one user-level Item with
    /// `clean`, after a harmless Item that must not mask it.
    fn plan_with(clean: CleanMethod) -> Result<Plan, PlanError> {
        let scan = scan(vec![
            item(
                "/home/ana/q/target",
                Category::BuildArtifacts,
                10,
                tree("/home/ana/q/target"),
            ),
            item("/home/ana/.cache/x", Category::BuildArtifacts, 10, clean),
        ]);
        Plan::from_selection(&scan, &ids(&[0, 1]), &[])
    }

    fn unsafe_path(path: &str, reason: UnsafePath) -> Result<Plan, PlanError> {
        Err(PlanError::UnsafeRemovePath {
            item: ItemId(1),
            path: path.to_string(),
            reason,
        })
    }

    #[test]
    fn an_rm_fallback_at_root_home_or_a_mount_root_is_refused() {
        let rows = [
            ("/", UnsafePath::Root),
            ("//", UnsafePath::Root),
            ("/home/ana", UnsafePath::Home),
            ("/home/ana/", UnsafePath::Home),
            ("/home//ana", UnsafePath::Home),
            ("/home", UnsafePath::HomeAncestor),
            ("/home/", UnsafePath::HomeAncestor),
            ("/mnt/data", UnsafePath::MountRoot),
            ("/mnt/data/", UnsafePath::MountRoot),
        ];
        for (path, reason) in rows {
            assert_eq!(plan_with(tree(path)), unsafe_path(path, reason), "{path}");
        }
    }

    #[test]
    fn a_non_canonical_remove_path_is_refused() {
        // `Path` would read each as a child of home, but the raw string runs:
        // a trailing `/` makes rm and find follow a symlink into its target.
        let trees = [
            "/home/ana/.cache/link/",
            "/home/ana//.cache/x",
            "/home/ana/./.cache/x",
            "/home/ana/.cache/x/.",
        ];
        for path in trees {
            assert_eq!(
                plan_with(tree(path)),
                unsafe_path(path, UnsafePath::NotCanonical),
                "{path}"
            );
        }
        let link = "/home/ana/.cache/link/";
        let pin = cargo_build_dir_config("/home/ana/p/target/");
        let commands: [&[&str]; 3] = [
            &["rm", "-rf", "--one-file-system", "--", link],
            &["find", link, "-xdev", "-mindepth", "1", "-delete"],
            &[
                "cargo",
                "clean",
                "--manifest-path",
                "/home/ana/p/Cargo.toml",
                "--target-dir",
                "/home/ana/p/target/",
                "--config",
                &pin,
            ],
        ];
        for argv in commands {
            let path = argv
                .iter()
                .find(|a| a.ends_with('/'))
                .copied()
                .unwrap_or("");
            assert_eq!(
                plan_with(tool(argv)),
                unsafe_path(path, UnsafePath::NotCanonical),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn rm_and_chmod_operands_are_read_only_after_the_pinned_prefix() {
        let args = |args: &[&str]| -> Vec<String> { args.iter().map(|a| a.to_string()).collect() };
        // An unlisted prefix is not skipped: no operand is read past it.
        let rm = |a: &[&str]| operands_after(&args(a), RM_PREFIX).map(|o| o.join(" "));
        let chmod = |a: &[&str]| operands_after(&args(a), CHMOD_PREFIX).map(|o| o.join(" "));
        assert_eq!(rm(&["-r", "-f", "/", "x"]), None);
        assert_eq!(rm(&["-rf", "--one-file-system"]), None);
        assert_eq!(
            rm(&["-rf", "--one-file-system", "--", "/home/ana/x"]),
            Some("/home/ana/x".to_string())
        );
        assert_eq!(chmod(&["u+w", "-R", "--", "/home/ana/x"]), None);
        assert_eq!(
            chmod(&["-R", "u+w", "--", "/home/ana/x"]),
            Some("/home/ana/x".to_string())
        );
        // So the removed-tree reader refuses it, whoever calls it.
        assert_eq!(
            removed_trees(&tool(&["rm", "-r", "-f", "/", "x"])),
            Err(UnsafePath::MissingOperand)
        );
        assert_eq!(
            removed_trees(&tool(&["chmod", "-R", "u+w", "/home/ana/x"])),
            Err(UnsafePath::MissingOperand)
        );
    }

    #[test]
    fn an_rm_inside_a_tool_command_is_checked_like_a_fallback() {
        let rm = [
            "rm",
            "-rf",
            "--one-file-system",
            "--",
            "/home/ana/.cache/a",
            HOME,
        ];
        assert_eq!(plan_with(tool(&rm)), unsafe_path(HOME, UnsafePath::Home));
        assert_eq!(
            plan_with(tool(&[
                "/usr/bin/rm",
                "-rf",
                "--one-file-system",
                "--",
                "/mnt/data"
            ])),
            unsafe_path("/mnt/data", UnsafePath::MountRoot)
        );
        let find = [
            "find",
            "/home/ana/.cache/a",
            "/",
            "-xdev",
            "-mindepth",
            "1",
            "-delete",
        ];
        assert_eq!(plan_with(tool(&find)), unsafe_path("/", UnsafePath::Root));
        // After `--`, an operand that looks like an option is still a path.
        assert_eq!(
            plan_with(tool(&["rm", "-rf", "--one-file-system", "--", "-x"])),
            unsafe_path("-x", UnsafePath::Relative)
        );
        // `cargo clean` removes its `--target-dir`, `uv` its `--cache-dir`.
        // Each `cargo` pins its build dir to `build_dir` first (D194).
        let manifest = "/home/ana/p/Cargo.toml";
        let cargo_argv = |build_dir: &str, rest: &[&str]| {
            let mut argv = vec![
                "cargo".to_string(),
                "clean".to_string(),
                "--manifest-path".to_string(),
                manifest.to_string(),
                "--config".to_string(),
                cargo_build_dir_config(build_dir),
            ];
            argv.extend(rest.iter().map(|a| a.to_string()));
            argv
        };
        let cargo = |build_dir: &str, rest: &[&str]| {
            plan_with(CleanMethod::ToolCommand {
                argv: cargo_argv(build_dir, rest),
            })
        };
        assert_eq!(
            cargo(HOME, &["--target-dir", HOME]),
            unsafe_path(HOME, UnsafePath::Home)
        );
        assert_eq!(
            cargo("/", &["--target-dir=/"]),
            unsafe_path("/", UnsafePath::Root)
        );
        assert_eq!(
            cargo("/mnt/data", &["--target-dir", "/mnt/data"]),
            unsafe_path("/mnt/data", UnsafePath::MountRoot)
        );
        // A repeated `--target-dir` does not reach the path check: the
        // allowlist admits each flag once (D64).
        let repeated = ["--target-dir", "/home/ana/p/target", "--target-dir=/home"];
        assert_eq!(
            cargo("/home/ana/p/target", &repeated),
            Err(PlanError::UnlistedProgram {
                item: ItemId(1),
                argv: cargo_argv("/home/ana/p/target", &repeated),
            })
        );
        // Without `--target-dir`, cargo picks a tree nobody was shown.
        assert_eq!(
            cargo("/home/ana/p/target", &[]),
            unsafe_path("", UnsafePath::MissingOperand)
        );
        assert_eq!(
            cargo("/home/ana/p/target", &["--target-dir"]),
            unsafe_path("", UnsafePath::MissingOperand)
        );
        // A flag whose value is another flag takes that flag as its value,
        // which leaves the swallowed flag's value off the row.
        let swallowed = [
            "cargo",
            "clean",
            "--target-dir",
            "--manifest-path",
            manifest,
        ];
        assert_eq!(
            plan_with(tool(&swallowed)),
            Err(PlanError::UnlistedProgram {
                item: ItemId(1),
                argv: swallowed.iter().map(|a| a.to_string()).collect(),
            })
        );
        let pin = cargo_build_dir_config("/home/ana/p/target");
        let relative = [
            "cargo",
            "clean",
            "--manifest-path",
            "p/Cargo.toml",
            "--target-dir",
            "/home/ana/p/target",
            "--config",
            &pin,
        ];
        assert_eq!(
            plan_with(tool(&relative)),
            unsafe_path("p/Cargo.toml", UnsafePath::Relative)
        );
        let parent = [
            "cargo",
            "clean",
            "--manifest-path=/home/ana/p/../Cargo.toml",
            "--target-dir",
            "/home/ana/p/target",
            "--config",
            &pin,
        ];
        assert_eq!(
            plan_with(tool(&parent)),
            unsafe_path("/home/ana/p/../Cargo.toml", UnsafePath::ParentComponent)
        );
        assert_eq!(
            plan_with(tool(&["uv", "cache", "clean", "--cache-dir", HOME])),
            unsafe_path(HOME, UnsafePath::Home)
        );
        assert_eq!(
            plan_with(tool(&["uv", "cache", "clean", "--cache-dir=/mnt/data"])),
            unsafe_path("/mnt/data", UnsafePath::MountRoot)
        );
        assert_eq!(
            plan_with(tool(&["uv", "cache", "clean", "--cache-dir"])),
            unsafe_path("", UnsafePath::MissingOperand)
        );
    }

    #[test]
    fn a_removal_that_could_cross_filesystems_is_refused() {
        // A `rm` without `--one-file-system` or a `find` without `-xdev` is
        // off its allowlist row (D65, D66).
        let argv = ["find", "/home/ana/.cache/x", "-mindepth", "1", "-delete"];
        assert_eq!(
            plan_with(tool(&argv)),
            Err(PlanError::UnlistedProgram {
                item: ItemId(1),
                argv: argv.iter().map(|a| a.to_string()).collect(),
            })
        );
        // The filesystem check stays behind the row as defence in depth.
        let unbounded: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
        assert_eq!(
            check_one_filesystem(ItemId(1), &unbounded),
            Err(PlanError::CrossesFilesystems {
                item: ItemId(1),
                argv: unbounded.clone(),
            })
        );
        let mount = ["find", "/home/ana/.cache/x", "-mount", "-delete"].map(String::from);
        assert_eq!(check_one_filesystem(ItemId(1), &mount), Ok(()));
        // `/mnt` holds the `/mnt/data` mount, which the flags alone would
        // only skip, not refuse.
        assert_eq!(
            plan_with(tree("/mnt")),
            unsafe_path("/mnt", UnsafePath::HoldsMountPoint)
        );
        assert_eq!(
            plan_with(tool(&["rm", "-rf", "--one-file-system", "--", "/mnt"])),
            unsafe_path("/mnt", UnsafePath::HoldsMountPoint)
        );
        assert_eq!(
            plan_with(tool(&[
                "find",
                "/mnt",
                "-xdev",
                "-mindepth",
                "1",
                "-delete"
            ])),
            unsafe_path("/mnt", UnsafePath::HoldsMountPoint)
        );
        assert!(plan_with(tree("/mnt/data/games/old")).is_ok());
    }

    #[test]
    fn relative_parent_and_non_utf8_remove_paths_are_refused() {
        assert_eq!(
            plan_with(tree("home/ana/.cache/x")),
            unsafe_path("home/ana/.cache/x", UnsafePath::Relative)
        );
        assert_eq!(
            plan_with(tool(&["find", ".", "-xdev", "-mindepth", "1", "-delete"])),
            unsafe_path(".", UnsafePath::Relative)
        );
        assert_eq!(
            plan_with(tree("/home/ana/x/..")),
            unsafe_path("/home/ana/x/..", UnsafePath::ParentComponent)
        );
        // A `rm` or `find` with no operand is off its allowlist row (D65,
        // D66), so only `cargo clean` reaches MissingOperand.
        // A NonUtf8 row needs a non-UTF-8 PathBuf, which only `std::os` or
        // `unsafe` can build; neither is allowed in this crate.
    }

    #[test]
    fn a_path_under_home_is_allowed() {
        assert!(plan_with(tree("/home/ana/.cache/x")).is_ok());
        assert!(plan_with(tree("/mnt/data/games/old")).is_ok());
        let rm = ["rm", "-rf", "--one-file-system", "--", "/home/ana/.cache/x"];
        assert!(plan_with(tool(&rm)).is_ok());
        let find = [
            "find",
            "/home/ana/.cache/x",
            "/home/ana/.cache/y",
            "-xdev",
            "-mindepth",
            "1",
            "-delete",
        ];
        assert!(plan_with(tool(&find)).is_ok());
        assert!(plan_with(tool(UV_CLEAN)).is_ok());
        let uv = ["uv", "cache", "clean", "--cache-dir=/home/ana/.cache/uv"];
        assert!(plan_with(tool(&uv)).is_ok());
        assert!(plan_with(cargo_clean("/home/ana/p")).is_ok());
        let cargo = [
            "cargo",
            "clean",
            "--manifest-path=/home/ana/p/Cargo.toml",
            "--target-dir=/home/ana/p/target",
            r#"--config=build.build-dir="/home/ana/p/target""#,
        ];
        assert!(plan_with(tool(&cargo)).is_ok());
        let swapped = [
            "cargo",
            "clean",
            "--config",
            r#"build.build-dir="/home/ana/p/target""#,
            "--target-dir",
            "/home/ana/p/target",
            "--manifest-path",
            "/home/ana/p/Cargo.toml",
        ];
        assert!(plan_with(tool(&swapped)).is_ok());
        // A path with a quote or a backslash is pinned TOML-escaped (D93).
        let odd = r#"/home/ana/a"b\c/target"#;
        let escaped = [
            "cargo",
            "clean",
            "--manifest-path",
            r#"/home/ana/a"b\c/Cargo.toml"#,
            "--target-dir",
            odd,
            "--config",
            r#"build.build-dir="/home/ana/a\"b\\c/target""#,
        ];
        assert!(plan_with(tool(&escaped)).is_ok(), "{odd}");
        assert!(plan_with(tool(&["gio", "trash", "--empty"])).is_ok());
        // A gated op is checked by validate, not by the remove-path rule.
        assert!(plan_with(privileged(PrivilegedOp::CoredumpClean)).is_ok());
    }

    /// The npm row's command, its cache pinned.
    const NPM_CLEAN: &[&str] = &[
        "npm",
        "cache",
        "clean",
        "--force",
        "--cache",
        "/home/ana/.npm",
    ];

    /// The pnpm row's command, its store pinned.
    const PNPM_PRUNE: &[&str] = &[
        "pnpm",
        "store",
        "prune",
        "--store-dir",
        "/home/ana/.local/share/pnpm/store",
    ];

    /// The yarn row's command, its cache pinned.
    const YARN_CLEAN: &[&str] = &[
        "yarn",
        "cache",
        "clean",
        "--cache-folder",
        "/home/ana/.cache/yarn",
    ];

    /// The bun row's command, which takes no arguments.
    const BUN_RM: &[&str] = &["bun", "pm", "cache", "rm"];

    #[test]
    fn node_detectors_tool_commands_plan() {
        let scan = scan(vec![
            item(
                "/home/ana/.npm/_cacache",
                Category::PackageCaches,
                400,
                tool(NPM_CLEAN),
            ),
            item(
                "/home/ana/.local/share/pnpm/store",
                Category::PackageCaches,
                300,
                tool(PNPM_PRUNE),
            ),
            item(
                "/home/ana/.cache/yarn",
                Category::PackageCaches,
                200,
                tool(YARN_CLEAN),
            ),
            item(
                "/home/ana/.bun/install/cache",
                Category::PackageCaches,
                100,
                tool(BUN_RM),
            ),
            item(
                "/home/ana/code/app/node_modules",
                Category::BuildArtifacts,
                500,
                tree("/home/ana/code/app/node_modules"),
            ),
        ]);
        let plan = plan_all(&scan);
        assert_eq!(plan.steps().len(), 5);
        for step in plan.steps() {
            assert_eq!(step.item_ids().len(), 1, "{step:?}");
            assert!(!step.needs_root(), "{step:?}");
        }
        let displays: Vec<&str> = plan.steps().iter().map(Step::display).collect();
        assert_eq!(
            displays,
            [
                "rm -rf --one-file-system -- /home/ana/code/app/node_modules",
                "npm cache clean --force --cache /home/ana/.npm",
                "pnpm store prune --store-dir /home/ana/.local/share/pnpm/store",
                "yarn cache clean --cache-folder /home/ana/.cache/yarn",
                "bun pm cache rm",
            ]
        );
        // npm also takes its pin as `--cache=<p>`.
        let joined = ["npm", "cache", "clean", "--force", "--cache=/home/ana/.npm"];
        assert!(plan_with(tool(&joined)).is_ok());
    }

    /// The Item `detector` makes of a bare directory at `path`, under
    /// [`HOME`], on a host with its own tool installed.
    fn detector_item(detector: &'static crate::detectors::Detector, path: &str) -> Item {
        use crate::detectors::{Candidate, Claim};
        use crate::domain::{DirEvidence, HostContext, ProjectContext};

        let dir = DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        };
        let host = HostContext {
            commands: BTreeSet::from([detector.id.to_string()]),
            ..HostContext::default()
        };
        let claim = Claim {
            detector,
            candidate: Candidate {
                dir: &dir,
                parent: None,
                grandparent: None,
                project: &ProjectContext::default(),
                home: Path::new(HOME),
                host: &host,
            },
        };
        claim.item(10)
    }

    #[test]
    fn paru_and_yay_plan_as_user_level_rm_steps() {
        use crate::detectors::{paru, yay};

        let scan = scan(vec![
            detector_item(&paru::DETECTOR, "/home/ana/.cache/paru/clone"),
            detector_item(&yay::DETECTOR, "/home/ana/.cache/yay"),
        ]);
        let plan = Plan::from_selection(&scan, &ids(&[0, 1]), &[]).unwrap();
        assert_eq!(plan.steps().len(), 2);
        for step in plan.steps() {
            assert!(!step.needs_root(), "{step:?}");
        }
        let mut displays: Vec<&str> = plan.steps().iter().map(Step::display).collect();
        displays.sort_unstable();
        assert_eq!(
            displays,
            [
                "rm -rf --one-file-system -- /home/ana/.cache/paru/clone",
                "rm -rf --one-file-system -- /home/ana/.cache/yay",
            ]
        );
    }

    #[test]
    fn npm_pnpm_and_yarn_must_pin_their_tree() {
        // Without its pin, each tool takes the tree from config files and the
        // environment, which the Plan does not pin (D67). No other flag may
        // move or widen it.
        let refused: &[&[&str]] = &[
            &["npm", "cache", "clean", "--force"],
            &["pnpm", "store", "prune"],
            &["yarn", "cache", "clean"],
            &[
                "npm",
                "cache",
                "clean",
                "--force",
                "--cache",
                "/home/ana/.npm",
                "--global",
            ],
            &[
                "npm",
                "cache",
                "clean",
                "--force",
                "--cache",
                "/home/ana/.npm",
                "--userconfig",
                "x",
            ],
            &["npm", "cache", "clean", "--cache", "/home/ana/.npm"],
            &[
                "pnpm",
                "store",
                "prune",
                "--store-dir",
                "/home/ana/.local/share/pnpm/store",
                "--config",
                "x",
            ],
            &[
                "pnpm",
                "store",
                "prune",
                "--store-dir",
                "/home/ana/.local/share/pnpm/store",
                "--dir",
                "/home/ana",
            ],
            &[
                "pnpm",
                "store",
                "prune",
                "--store-dir",
                "/home/ana/.local/share/pnpm/store",
                "--store-dir=/home/ana",
            ],
            &[
                "yarn",
                "cache",
                "clean",
                "--cache-folder",
                "/home/ana/.cache/yarn",
                "--global",
            ],
            &[
                "yarn",
                "cache",
                "clean",
                "--cache-folder",
                "/home/ana/.cache/yarn",
                "--cache-folder",
                "/home/ana/.cache/yarn",
            ],
        ];
        for argv in refused {
            assert_eq!(
                plan_with(tool(argv)),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
    }

    /// The program and endpoint every docker prune the detector emits starts
    /// with (D107).
    const DOCKER_PINNED: [&str; 3] = ["/usr/bin/docker", "--host", "unix:///var/run/docker.sock"];

    /// The subcommands of the five user-level prunes the docker detector
    /// emits, after [`DOCKER_PINNED`] (D106).
    const DOCKER_PRUNES: [&[&str]; 5] = [
        &["builder", "prune", "-f"],
        &["image", "prune", "-f"],
        &["image", "prune", "-a", "-f"],
        &["container", "prune", "-f"],
        &["volume", "prune", "-f"],
    ];

    /// `rest` after [`DOCKER_PINNED`].
    fn pinned<'a>(rest: &[&'a str]) -> Vec<&'a str> {
        [&DOCKER_PINNED[..], rest].concat()
    }

    #[test]
    fn the_five_pinned_docker_prunes_plan_as_user_level_steps() {
        for program in ["/usr/bin/docker", "docker"] {
            for args in DOCKER_PRUNES {
                let mut argv = pinned(args);
                argv[0] = program;
                let plan = plan_with(tool(&argv)).unwrap_or_else(|e| panic!("{argv:?}: {e:?}"));
                let want = StepKind::UserCommand {
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                };
                let step = plan.steps().iter().find(|s| *s.kind() == want);
                assert!(step.is_some_and(|s| !s.needs_root()), "{argv:?}");
            }
        }
    }

    #[test]
    fn docker_prunes_sharing_one_path_plan_one_at_a_time_by_qualified_key() {
        let prune = |label: &'static str, args: &[&str]| Item {
            detector: "docker",
            label,
            safety: Safety::YourCall,
            ..item(
                "/var/lib/docker",
                Category::Containers,
                10,
                tool(&pinned(args)),
            )
        };
        let scan = scan(vec![
            prune("Unused images", &["image", "prune", "-a", "-f"]),
            prune("Volumes", &["volume", "prune", "-f"]),
            prune("Build cache", &["builder", "prune", "-f"]),
        ]);
        let key = |label: &str| PathBuf::from(format!("/var/lib/docker\0docker\0{label}"));
        let picked = scan
            .ids_of(&[key("Volumes"), key("Build cache")])
            .expect("each key names one Item");
        let plan = Plan::from_selection(&scan, &picked, &[]).expect("the prunes plan");
        let argvs: Vec<&StepKind> = plan.steps().iter().map(|s| s.kind()).collect();
        let user = |args: &[&str]| StepKind::UserCommand {
            argv: pinned(args).iter().map(|a| a.to_string()).collect(),
        };
        assert_eq!(argvs.len(), 2);
        assert!(argvs.contains(&&user(&["volume", "prune", "-f"])));
        assert!(argvs.contains(&&user(&["builder", "prune", "-f"])));
        assert!(!argvs.contains(&&user(&["image", "prune", "-a", "-f"])));
    }

    #[test]
    fn a_docker_prune_with_any_other_argument_or_program_path_is_unlisted() {
        // Each row is `Tail::Empty` and pins `--host` to the rootful socket:
        // no flag can widen a prune or point it at another daemon, and only
        // the five pinned prunes are listed (D106, D107). An argv never holds
        // `~`, which the shell rule refuses, so a home-local docker is
        // written expanded.
        let sock = "unix:///var/run/docker.sock";
        let mut refused: Vec<Vec<&str>> = Vec::new();
        // The former unpinned rows, which follow DOCKER_HOST and contexts.
        for program in ["docker", "/usr/bin/docker"] {
            for args in DOCKER_PRUNES {
                refused.push([&[program], args].concat());
            }
        }
        refused.extend([
            // The endpoint written any other way, or another endpoint.
            vec!["/usr/bin/docker", "-H", sock, "volume", "prune", "-f"],
            vec![
                "/usr/bin/docker",
                "--host=unix:///var/run/docker.sock",
                "volume",
                "prune",
                "-f",
            ],
            vec![
                "/usr/bin/docker",
                "--host",
                "tcp://10.0.0.1:2375",
                "volume",
                "prune",
                "-f",
            ],
            vec![
                "/usr/bin/docker",
                "--host",
                "ssh://u@h",
                "volume",
                "prune",
                "-f",
            ],
            vec![
                "/usr/bin/docker",
                "--context",
                "default",
                "volume",
                "prune",
                "-f",
            ],
            vec!["/usr/bin/docker", "volume", "prune", "-f", "--host", sock],
            vec!["/usr/bin/docker", "volume", "--host", sock, "prune", "-f"],
            pinned(&["--host", "ssh://u@h", "image", "prune", "-f"]),
            // A pinned prune widened, reordered, cut short or spanning kinds.
            pinned(&["volume", "prune", "-f", "-a"]),
            pinned(&["volume", "prune", "-a", "-f"]),
            pinned(&["builder", "prune", "-f", "--all"]),
            pinned(&["image", "prune", "-f", "--filter", "until=1h"]),
            pinned(&["system", "prune", "-f"]),
            pinned(&["image", "prune"]),
        ]);
        // The pinned argv under any other program path.
        for program in [
            "/home/ana/.local/bin/docker",
            "/bin/docker",
            "/usr/local/bin/docker",
        ] {
            let mut argv = pinned(&["image", "prune", "-f"]);
            argv[0] = program;
            refused.push(argv);
        }
        for argv in refused {
            assert_eq!(
                plan_with(tool(&argv)),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn the_user_flatpak_uninstall_plans_as_a_user_level_step() {
        for program in ["/usr/bin/flatpak", "flatpak"] {
            let argv = [program, "uninstall", "--user", "--unused", "-y"];
            let plan = plan_with(tool(&argv)).unwrap_or_else(|e| panic!("{argv:?}: {e:?}"));
            let want = StepKind::UserCommand {
                argv: argv.iter().map(|a| a.to_string()).collect(),
            };
            let step = plan.steps().iter().find(|s| *s.kind() == want);
            assert!(step.is_some_and(|s| !s.needs_root()), "{argv:?}");
        }
    }

    #[test]
    fn a_flatpak_uninstall_with_any_other_argument_or_program_path_is_unlisted() {
        let refused: [&[&str]; 9] = [
            &[
                "/usr/bin/flatpak",
                "uninstall",
                "--user",
                "--unused",
                "-y",
                "--delete-data",
            ],
            &[
                "/usr/bin/flatpak",
                "uninstall",
                "--user",
                "--unused",
                "-y",
                "org.gnome.Platform",
            ],
            &["/usr/bin/flatpak", "uninstall", "--user", "--all", "-y"],
            &[
                "/usr/bin/flatpak",
                "uninstall",
                "--system",
                "--unused",
                "-y",
            ],
            &["/usr/bin/flatpak", "uninstall", "--unused", "-y"],
            &["/usr/bin/flatpak", "uninstall", "--user", "-y", "--unused"],
            &["/usr/bin/flatpak", "uninstall", "--user", "--unused"],
            &["/usr/bin/flatpak", "remove", "--user", "--unused", "-y"],
            &[
                "/home/ana/.local/bin/flatpak",
                "uninstall",
                "--user",
                "--unused",
                "-y",
            ],
        ];
        for argv in refused {
            assert_eq!(
                plan_with(tool(argv)),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn node_cache_pins_are_path_checked() {
        let pinned = |program: &[&str], flag: &str, dir: &str| {
            let mut argv = program.to_vec();
            argv.extend_from_slice(&[flag, dir]);
            plan_with(tool(&argv))
        };
        let rows: [(&[&str], &str); 3] = [
            (&["npm", "cache", "clean", "--force"], "--cache"),
            (&["pnpm", "store", "prune"], "--store-dir"),
            (&["yarn", "cache", "clean"], "--cache-folder"),
        ];
        for (program, flag) in rows {
            assert_eq!(
                pinned(program, flag, HOME),
                unsafe_path(HOME, UnsafePath::Home),
                "{program:?}"
            );
            assert_eq!(
                pinned(program, flag, "/"),
                unsafe_path("/", UnsafePath::Root),
                "{program:?}"
            );
            assert_eq!(
                pinned(program, flag, ".npm"),
                unsafe_path(".npm", UnsafePath::Relative),
                "{program:?}"
            );
            assert_eq!(
                pinned(program, flag, "/mnt/data"),
                unsafe_path("/mnt/data", UnsafePath::MountRoot),
                "{program:?}"
            );
            let mut bare = program.to_vec();
            bare.push(flag);
            assert_eq!(
                plan_with(tool(&bare)),
                unsafe_path("", UnsafePath::MissingOperand),
                "{program:?}"
            );
        }
        assert_eq!(
            plan_with(tool(&["npm", "cache", "clean", "--force", "--cache=/"])),
            unsafe_path("/", UnsafePath::Root)
        );
        // The npm Step removes `~/.npm`, which holds `~/.npm/_cacache`.
        let scan = scan(vec![
            item(
                "/home/ana/.npm",
                Category::PackageCaches,
                400,
                tool(NPM_CLEAN),
            ),
            item(
                "/home/ana/.npm/_cacache",
                Category::PackageCaches,
                300,
                tree("/home/ana/.npm/_cacache"),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&scan, &ids(&[0, 1]), &[]),
            Err(PlanError::OverlappingRemoval {
                outer: ItemId(0),
                inner: ItemId(1),
            })
        );
    }

    #[test]
    fn bun_pm_cache_rm_takes_no_arguments() {
        assert!(plan_with(tool(BUN_RM)).is_ok());
        let refused: &[&[&str]] = &[
            &["bun", "pm", "cache", "rm", "/x"],
            &["bun", "pm", "cache", "rm", "--global"],
            &["bun", "pm", "cache", "rm", "-g"],
        ];
        for argv in refused {
            assert_eq!(
                plan_with(tool(argv)),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
        // It names no tree, so two Steps running it are only a duplicate.
        let scan = scan(vec![
            item(
                "/home/ana/.bun/install/cache",
                Category::PackageCaches,
                100,
                tool(BUN_RM),
            ),
            item(
                "/home/ana/.cache/bun",
                Category::BuildArtifacts,
                50,
                tool(BUN_RM),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&scan, &ids(&[0, 1]), &[]),
            Err(PlanError::DuplicateCommand {
                first: ItemId(0),
                second: ItemId(1),
            })
        );
    }

    /// The conda row's package-cache command, which takes no arguments.
    const CONDA_CLEAN: &[&str] = &["conda", "clean", "--all", "-y"];

    /// The conda row's environment removal, pinned to `prefix`.
    fn conda_env_remove(prefix: &str) -> CleanMethod {
        tool(&["conda", "env", "remove", "-y", "--prefix", prefix])
    }

    #[test]
    fn conda_clean_and_a_pinned_env_remove_plan_as_user_level_steps() {
        let scan = scan(vec![
            item(
                "/home/ana/miniconda3/pkgs",
                Category::PackageCaches,
                300,
                tool(CONDA_CLEAN),
            ),
            item(
                "/home/ana/.conda/pkgs",
                Category::PackageCaches,
                200,
                tool(CONDA_CLEAN),
            ),
            item(
                "/home/ana/miniconda3/envs/ml",
                Category::PackageCaches,
                100,
                conda_env_remove("/home/ana/miniconda3/envs/ml"),
            ),
        ]);
        let plan = plan_all(&scan);
        for step in plan.steps() {
            assert!(!step.needs_root(), "{step:?}");
        }
        let mut displays: Vec<(&str, usize)> = plan
            .steps()
            .iter()
            .map(|s| (s.display(), s.item_ids().len()))
            .collect();
        displays.sort_unstable();
        // `conda clean` names no tree, so its two Items share one Step.
        assert_eq!(
            displays,
            [
                ("conda clean --all -y", 2),
                (
                    "conda env remove -y --prefix /home/ana/miniconda3/envs/ml",
                    1
                ),
            ]
        );
        let joined = [
            "conda",
            "env",
            "remove",
            "-y",
            "--prefix=/home/ana/.conda/envs/x",
        ];
        assert!(plan_with(tool(&joined)).is_ok());
    }

    #[test]
    fn a_conda_argv_other_than_its_two_rows_is_unlisted() {
        let refused: &[&[&str]] = &[
            &["conda", "env", "remove", "-n", "ml", "-y"],
            &["conda", "env", "remove", "-y", "-n", "ml"],
            &["conda", "env", "remove", "-y"],
            &[
                "conda",
                "env",
                "remove",
                "--prefix",
                "/home/ana/miniconda3/envs/ml",
            ],
            &[
                "conda",
                "env",
                "remove",
                "-y",
                "--prefix",
                "/home/ana/miniconda3/envs/ml",
                "--prefix",
                "/home/ana/miniconda3/envs/web",
            ],
            &[
                "conda",
                "env",
                "remove",
                "-y",
                "--prefix",
                "/home/ana/miniconda3/envs/ml",
                "--all",
            ],
            &["conda", "clean", "--all", "-y", "--force-pkgs-dirs"],
            &["conda", "clean", "--all"],
            &["conda", "clean", "-y", "--all"],
            &["conda", "remove", "--all", "-y"],
            &["/home/ana/miniconda3/bin/conda", "clean", "--all", "-y"],
        ];
        for argv in refused {
            assert_eq!(
                plan_with(tool(argv)),
                Err(PlanError::UnlistedProgram {
                    item: ItemId(1),
                    argv: argv.iter().map(|a| a.to_string()).collect(),
                }),
                "{argv:?}"
            );
        }
        assert!(plan_with(tool(&["/usr/bin/conda", "clean", "--all", "-y"])).is_ok());
    }

    #[test]
    fn a_conda_env_prefix_is_path_checked() {
        assert_eq!(
            plan_with(conda_env_remove("/")),
            unsafe_path("/", UnsafePath::Root)
        );
        assert_eq!(
            plan_with(conda_env_remove(HOME)),
            unsafe_path(HOME, UnsafePath::Home)
        );
        assert_eq!(
            plan_with(conda_env_remove("envs/ml")),
            unsafe_path("envs/ml", UnsafePath::Relative)
        );
        assert_eq!(
            plan_with(conda_env_remove("/mnt/data")),
            unsafe_path("/mnt/data", UnsafePath::MountRoot)
        );
        assert_eq!(
            plan_with(tool(&["conda", "env", "remove", "-y", "--prefix"])),
            unsafe_path("", UnsafePath::MissingOperand)
        );
        // The env Step removes its prefix, so an Item inside it overlaps.
        let scan = scan(vec![
            item(
                "/home/ana/miniconda3/envs/ml",
                Category::PackageCaches,
                100,
                conda_env_remove("/home/ana/miniconda3/envs/ml"),
            ),
            item(
                "/home/ana/miniconda3/envs/ml/lib",
                Category::PackageCaches,
                50,
                tree("/home/ana/miniconda3/envs/ml/lib"),
            ),
        ]);
        assert_eq!(
            Plan::from_selection(&scan, &ids(&[0, 1]), &[]),
            Err(PlanError::OverlappingRemoval {
                outer: ItemId(0),
                inner: ItemId(1),
            })
        );
    }

    /// Two merged uv Items, two standalone `RemoveTree` Items and a gate.
    fn fingerprint_scan() -> ScanResult {
        scan(vec![
            item(
                "/home/ana/.cache/uv/wheels-v5",
                Category::PackageCaches,
                1024,
                tool(UV_CLEAN),
            ),
            item(
                "/home/ana/.cache/uv/archive-v0",
                Category::PackageCaches,
                2048,
                tool(UV_CLEAN),
            ),
            item(
                "/home/ana/a/target",
                Category::BuildArtifacts,
                10,
                tree("/home/ana/a/target"),
            ),
            item(
                "/home/ana/b/target",
                Category::BuildArtifacts,
                20,
                tree("/home/ana/b/target"),
            ),
            item(
                "/var/lib/systemd/coredump",
                Category::SystemApps,
                300,
                privileged(PrivilegedOp::CoredumpClean),
            ),
        ])
    }

    #[test]
    fn the_fingerprint_is_stable_and_tracks_the_selection() {
        let scan = fingerprint_scan();
        let plan = Plan::from_selection(&scan, &ids(&[0, 1, 2, 3, 4]), &[]).unwrap();
        let again = Plan::from_selection(&scan, &ids(&[4, 3, 2, 1, 0, 2]), &[]).unwrap();
        assert_eq!(again.fingerprint(), plan.fingerprint());

        let one_uv = Plan::from_selection(&scan, &ids(&[0, 2, 3, 4]), &[]).unwrap();
        assert_eq!(one_uv.steps().len(), plan.steps().len());
        assert_ne!(one_uv.fingerprint(), plan.fingerprint());

        let one_tree = Plan::from_selection(&scan, &ids(&[0, 1, 2, 4]), &[]).unwrap();
        assert_ne!(one_tree.fingerprint(), plan.fingerprint());
    }

    #[test]
    fn an_item_selected_twice_yields_the_plan_for_it_selected_once() {
        let scan = mixed_scan();
        let once = Plan::from_selection(&scan, &ids(&[0, 1, 2]), &[]).unwrap();
        let twice = Plan::from_selection(&scan, &ids(&[0, 1, 1, 2, 1]), &[]).unwrap();
        assert_eq!(twice, once);
        assert_eq!(twice.fingerprint(), once.fingerprint());
        let holding: Vec<&[ItemId]> = twice
            .steps()
            .iter()
            .map(Step::item_ids)
            .filter(|step_ids| step_ids.contains(&ItemId(1)))
            .collect();
        let [step_ids] = holding.as_slice() else {
            panic!("expected one Step with Item 1, got {holding:?}");
        };
        assert_eq!(step_ids.iter().filter(|&&id| id == ItemId(1)).count(), 1);
    }

    #[test]
    fn check_fingerprint_refuses_a_different_plan() {
        let scan = fingerprint_scan();
        let plan = Plan::from_selection(&scan, &ids(&[0, 1, 2, 3, 4]), &[]).unwrap();
        let other = Plan::from_selection(&scan, &ids(&[0, 1, 2, 3]), &[]).unwrap();
        assert_eq!(plan.check_fingerprint(plan.fingerprint()), Ok(()));
        assert_eq!(
            plan.check_fingerprint(other.fingerprint()),
            Err(PlanError::FingerprintMismatch {
                reviewed: other.fingerprint(),
                actual: plan.fingerprint(),
            })
        );
    }

    // The fingerprint hashes rail_id, not the serde name, so a serde rename
    // must not pass unnoticed.
    #[test]
    fn category_rail_ids_match_serde() {
        let every = [
            Category::BuildArtifacts,
            Category::PackageCaches,
            Category::Containers,
            Category::Snapshots,
            Category::LargeFilesGames,
            Category::SystemApps,
        ];
        for category in every {
            assert_eq!(
                serde_json::to_string(&category).unwrap(),
                format!("\"{}\"", rail_id(category))
            );
        }
    }

    #[test]
    fn a_move_path_reads_the_webviews_path_and_target_dir_and_nothing_else() {
        let read: MovePath =
            serde_json::from_str(r#"{"path":"/home/ana/vm.img","targetDir":"/mnt/disk2"}"#)
                .unwrap();
        assert_eq!(
            read,
            MovePath {
                path: PathBuf::from("/home/ana/vm.img"),
                target_dir: PathBuf::from("/mnt/disk2"),
            }
        );
        assert!(serde_json::from_str::<MovePath>(
            r#"{"path":"/home/ana/vm.img","target_dir":"/mnt/disk2"}"#
        )
        .is_err());
        assert!(serde_json::from_str::<MovePath>(r#"{"path":"/home/ana/vm.img"}"#).is_err());
    }

    #[test]
    fn plan_serialises_to_the_pinned_json_shape() {
        let scan = fingerprint_scan();
        let plan = Plan::from_selection(&scan, &ids(&[0, 1, 4]), &[]).unwrap();
        // Pinned: a change here means every reviewed Plan stops matching, so
        // bump FINGERPRINT_VERSION with it.
        assert_eq!(plan.fingerprint().to_string(), "0258d7415b7b9d1a");
        let expected = concat!(
            r#"{"steps":["#,
            r#"{"id":1,"title":"Test","category":"package-caches","itemIds":[0,1],"#,
            r#""itemPaths":["/home/ana/.cache/uv/wheels-v5","/home/ana/.cache/uv/archive-v0"],"#,
            r#""display":"uv cache clean --cache-dir /home/ana/.cache/uv","#,
            r#""kind":{"kind":"user-command","#,
            r#""argv":["uv","cache","clean","--cache-dir","/home/ana/.cache/uv"]},"#,
            r#""needsRoot":false,"expectedBytes":3072,"dependsOn":[]},"#,
            r#"{"id":2,"title":"Test","category":"system-apps","itemIds":[4],"#,
            r#""itemPaths":["/var/lib/systemd/coredump"],"#,
            r#""display":"/usr/bin/find /var/lib/systemd/coredump -xdev -mindepth 1 "#,
            r#"-maxdepth 1 -type f -name 'core.*' -delete","#,
            r#""kind":{"kind":"privileged","op":{"op":"coredump-clean"}},"#,
            r#""needsRoot":true,"expectedBytes":300,"dependsOn":[]}],"#,
            r#""fingerprint":"0258d7415b7b9d1a"}"#,
        );
        assert_eq!(serde_json::to_string(&plan).unwrap(), expected);
    }

    /// The one Step a single user-level Item with `clean` at `path` plans to.
    fn only_step(path: &str, clean: CleanMethod) -> Step {
        let scan = scan(vec![item(path, Category::BuildArtifacts, 10, clean)]);
        let plan = Plan::from_selection(&scan, &ids(&[0]), &[]).unwrap();
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        step.clone()
    }

    fn paths(paths: &[&str]) -> Vec<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn removed_operands_are_the_trees_each_step_removes() {
        let rows = [
            (tree("/home/ana/p/target"), vec!["/home/ana/p/target"]),
            (
                tool(&[
                    "rm",
                    "-rf",
                    "--one-file-system",
                    "--",
                    "/home/ana/.cache/x",
                    "/home/ana/.cache/y",
                ]),
                vec!["/home/ana/.cache/x", "/home/ana/.cache/y"],
            ),
            (
                tool(&[
                    "find",
                    "/home/ana/.cache/x",
                    "-xdev",
                    "-mindepth",
                    "1",
                    "-delete",
                ]),
                vec!["/home/ana/.cache/x"],
            ),
            (cargo_clean("/home/ana/p"), vec!["/home/ana/p/target"]),
            (tool(UV_CLEAN), vec!["/home/ana/.cache/uv"]),
            (tool(&["gio", "trash", "--empty"]), vec![]),
            (
                tool(&["docker", "--host", DOCKER_SOCKET, "builder", "prune", "-f"]),
                vec![],
            ),
        ];
        for (clean, expected) in rows {
            let display = clean.display();
            let step = only_step("/home/ana/.cache/x", clean);
            assert_eq!(step.removed_operands(), paths(&expected), "{display}");
        }
    }

    #[test]
    fn a_gated_step_has_no_removed_operands() {
        let step = only_step(
            "/var/lib/systemd/coredump",
            privileged(PrivilegedOp::CoredumpClean),
        );
        assert!(step.needs_root());
        assert_eq!(step.removed_operands(), Vec::<PathBuf>::new());
    }

    #[test]
    fn project_roots_are_owner_groups_then_cargo_manifest_dirs() {
        let owned = |path: &str, kind: OwnerKind, group: Option<&str>| Item {
            owner: Some(Owner {
                kind,
                group: group.map(PathBuf::from),
                worktree: None,
            }),
            ..item(path, Category::PackageCaches, 10, tool(UV_CLEAN))
        };
        let owners = scan(vec![
            owned(
                "/home/ana/.cache/uv/a",
                OwnerKind::Repo,
                Some("/home/ana/p"),
            ),
            owned(
                "/home/ana/.cache/uv/b",
                OwnerKind::Repo,
                Some("/home/ana/p"),
            ),
            owned("/home/ana/.cache/uv/c", OwnerKind::Repo, None),
            owned(
                "/home/ana/.cache/uv/d",
                OwnerKind::Repo,
                Some("/home/ana/q"),
            ),
            owned(
                "/home/ana/.cache/uv/e",
                OwnerKind::BuildLeftover,
                Some("/home/ana/aur/foo"),
            ),
        ]);
        let plan = Plan::from_selection(&owners, &ids(&[0, 1, 2, 3, 4]), &[]).unwrap();
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        assert_eq!(
            step.project_roots(),
            paths(&["/home/ana/p", "/home/ana/q", "/home/ana/aur/foo"])
        );

        let cargo = Item {
            owner: Some(Owner {
                kind: OwnerKind::Worktree,
                group: Some(PathBuf::from("/home/ana/main")),
                worktree: None,
            }),
            ..item(
                "/home/ana/wt/target",
                Category::BuildArtifacts,
                10,
                cargo_clean("/home/ana/wt"),
            )
        };
        let plan = Plan::from_selection(&scan(vec![cargo]), &ids(&[0]), &[]).unwrap();
        assert_eq!(plan.steps()[0].project_roots(), paths(&["/home/ana/wt"]));

        let bare = only_step("/home/ana/p/target", tree("/home/ana/p/target"));
        assert_eq!(bare.project_roots(), Vec::<PathBuf>::new());
    }

    #[test]
    fn project_roots_leave_out_home_and_its_ancestors() {
        let owned = |path: &str, group: &str, clean: CleanMethod| Item {
            owner: Some(Owner {
                kind: OwnerKind::Repo,
                group: Some(PathBuf::from(group)),
                worktree: None,
            }),
            ..item(path, Category::BuildArtifacts, 10, clean)
        };
        let rows = [
            owned("/home/ana/target", HOME, tree("/home/ana/target")),
            owned("/home/ana/target", "/home", tree("/home/ana/target")),
            owned("/home/ana/target", HOME, cargo_clean(HOME)),
            owned("/home/ana/target", "/home", cargo_clean(HOME)),
        ];
        for row in rows {
            let plan = Plan::from_selection(&scan(vec![row]), &ids(&[0]), &[]).unwrap();
            assert_eq!(plan.steps()[0].project_roots(), Vec::<PathBuf>::new());
        }

        let nested = owned("/home/ana/p/target", HOME, cargo_clean("/home/ana/p"));
        let plan = Plan::from_selection(&scan(vec![nested]), &ids(&[0]), &[]).unwrap();
        assert_eq!(plan.steps()[0].project_roots(), paths(&["/home/ana/p"]));
    }

    #[test]
    fn unsafe_remove_path_holds_the_root_home_and_mount_rules() {
        let home = Path::new(HOME);
        let mounts = paths(&["/", "/home", "/mnt/data"]);
        let rows = [
            ("/", Some(UnsafePath::Root)),
            ("/home/ana", Some(UnsafePath::Home)),
            ("/home", Some(UnsafePath::HomeAncestor)),
            ("/mnt/data", Some(UnsafePath::MountRoot)),
            ("/mnt", Some(UnsafePath::HoldsMountPoint)),
            ("/home/ana/.cache/foo", None),
            ("/mnt/data/old", None),
        ];
        for (path, expected) in rows {
            assert_eq!(
                unsafe_remove_path(Path::new(path), home, &mounts),
                expected,
                "{path}"
            );
        }
    }

    #[test]
    fn unsafe_path_serialises_kebab_case() {
        assert_eq!(
            serde_json::to_string(&UnsafePath::HoldsMountPoint).unwrap(),
            r#""holds-mount-point""#
        );
    }

    /// A file Item found by `detector`, as a move takes it.
    fn movable(path: &str, detector: &'static str, size: u64) -> Item {
        Item {
            detector,
            label: "VM image",
            ..item(path, Category::LargeFilesGames, size, tree(path))
        }
    }

    fn move_to(item: usize, target_dir: &str) -> MoveRequest {
        MoveRequest {
            item: ItemId(item),
            target_dir: PathBuf::from(target_dir),
        }
    }

    /// A VM image, a large file with a space in its name, and a uv cache.
    fn move_scan() -> ScanResult {
        scan(vec![
            movable("/home/ana/vm/win11.qcow2", "vm-image", 40 << 30),
            movable("/home/ana/Videos/old trip.mkv", "large-file", 6 << 30),
            item(
                "/home/ana/.cache/uv",
                Category::PackageCaches,
                100,
                tool(UV_CLEAN),
            ),
        ])
    }

    fn strings(argv: &[&str]) -> Vec<String> {
        argv.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn a_move_builds_one_user_level_step_with_the_four_pinned_argvs() {
        let scan = move_scan();
        let plan = Plan::from_selection(&scan, &[], &[move_to(0, "/mnt/data/VMs")]).unwrap();
        let [step] = plan.steps() else {
            panic!("expected one Step, got {:?}", plan.steps());
        };
        let src = "/home/ana/vm/win11.qcow2";
        let dst = "/mnt/data/VMs/win11.qcow2";
        assert_eq!(
            step.kind(),
            &StepKind::Move {
                source: PathBuf::from(src),
                destination: PathBuf::from(dst),
                argvs: vec![
                    strings(&[
                        "cp",
                        "--no-dereference",
                        "--no-target-directory",
                        "--no-clobber",
                        "--sparse=auto",
                        "--preserve=timestamps",
                        "--",
                        src,
                        dst,
                    ]),
                    strings(&["sync", "--data", "--", dst]),
                    strings(&["cmp", "--silent", "--", src, dst]),
                    strings(&["rm", "--", src]),
                ],
            }
        );
        assert!(!step.needs_root());
        assert_eq!(step.expected_bytes(), 40 << 30);
        assert_eq!(step.item_ids(), [ItemId(0)]);
        assert_eq!(step.item_paths(), [PathBuf::from(src)]);
        assert_eq!(step.removed_operands(), [PathBuf::from(src)]);
        assert_eq!(step.category(), Category::LargeFilesGames);
        assert_eq!(step.title(), "VM image");
    }

    /// The golden Move command lines; `src/state/categoryTable.test.ts`
    /// pins the panel's `moveCommandLines` to the same file.
    const MOVE_COMMAND_LINES: &str = include_str!("fixtures/move-command-lines.json");

    #[test]
    fn a_move_step_displays_the_shared_fixture_lines() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(MOVE_COMMAND_LINES).unwrap();
        assert!(cases.len() >= 4);
        for case in cases {
            let source = case["source"].as_str().unwrap();
            let target_dir = case["targetDir"].as_str().unwrap();
            let lines: Vec<&str> = case["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap())
                .collect();
            let scan = scan(vec![movable(source, "large-file", 1 << 30)]);
            let plan = Plan::from_selection(&scan, &[], &[move_to(0, target_dir)]).unwrap();
            let [step] = plan.steps() else {
                panic!("expected one Step, got {:?}", plan.steps());
            };
            assert_eq!(
                step.display().split('\n').collect::<Vec<_>>(),
                lines,
                "{source} into {target_dir}"
            );
        }
    }

    #[test]
    fn a_move_step_serialises_with_kind_move() {
        let scan = move_scan();
        let plan = Plan::from_selection(&scan, &[], &[move_to(0, "/mnt/data/VMs")]).unwrap();
        let expected = concat!(
            r#"{"kind":"move","source":"/home/ana/vm/win11.qcow2","#,
            r#""destination":"/mnt/data/VMs/win11.qcow2","argvs":["#,
            r#"["cp","--no-dereference","--no-target-directory","--no-clobber","#,
            r#""--sparse=auto","--preserve=timestamps","--","#,
            r#""/home/ana/vm/win11.qcow2","/mnt/data/VMs/win11.qcow2"],"#,
            r#"["sync","--data","--","/mnt/data/VMs/win11.qcow2"],"#,
            r#"["cmp","--silent","--","/home/ana/vm/win11.qcow2","/mnt/data/VMs/win11.qcow2"],"#,
            r#"["rm","--","/home/ana/vm/win11.qcow2"]]}"#,
        );
        assert_eq!(
            serde_json::to_string(plan.steps()[0].kind()).unwrap(),
            expected
        );
        let json = serde_json::to_string(&plan.steps()[0]).unwrap();
        assert!(json.contains(r#""needsRoot":false"#), "{json}");
    }

    #[test]
    fn a_move_step_displays_its_four_lines_quoting_a_path_with_a_space() {
        let scan = move_scan();
        let plan = Plan::from_selection(&scan, &[], &[move_to(1, "/mnt/data/My Videos")]).unwrap();
        let lines: Vec<&str> = plan.steps()[0].display().lines().collect();
        assert_eq!(
            lines,
            [
                "cp --no-dereference --no-target-directory --no-clobber --sparse=auto \
                 --preserve=timestamps -- '/home/ana/Videos/old trip.mkv' \
                 '/mnt/data/My Videos/old trip.mkv'",
                "sync --data -- '/mnt/data/My Videos/old trip.mkv'",
                "cmp --silent -- '/home/ana/Videos/old trip.mkv' \
                 '/mnt/data/My Videos/old trip.mkv'",
                "rm -- '/home/ana/Videos/old trip.mkv'",
            ]
        );
    }

    #[test]
    fn plans_differing_only_in_target_dir_differ_in_fingerprint() {
        assert_eq!(FINGERPRINT_VERSION, "leteo-plan-v2");
        let scan = move_scan();
        let to_data =
            Plan::from_selection(&scan, &ids(&[2]), &[move_to(0, "/mnt/data/VMs")]).unwrap();
        let to_backup =
            Plan::from_selection(&scan, &ids(&[2]), &[move_to(0, "/mnt/backup")]).unwrap();
        let again =
            Plan::from_selection(&scan, &ids(&[2]), &[move_to(0, "/mnt/data/VMs")]).unwrap();
        assert_eq!(again.fingerprint(), to_data.fingerprint());
        assert_ne!(to_backup.fingerprint(), to_data.fingerprint());
        assert_eq!(
            to_data.check_fingerprint(to_backup.fingerprint()),
            Err(PlanError::FingerprintMismatch {
                reviewed: to_backup.fingerprint(),
                actual: to_data.fingerprint(),
            })
        );
        assert_eq!(to_data.check_fingerprint(to_data.fingerprint()), Ok(()));
    }

    #[test]
    fn a_move_step_never_merges() {
        let scan = scan(vec![
            movable("/home/ana/vm/a.qcow2", "vm-image", 10),
            movable("/home/ana/vm/b.qcow2", "vm-image", 10),
            movable("/home/ana/old/c.iso", "large-file", 10),
        ]);
        let plan = Plan::from_selection(
            &scan,
            &ids(&[2]),
            &[move_to(0, "/mnt/data"), move_to(1, "/mnt/data")],
        )
        .unwrap();
        assert_eq!(plan.steps().len(), 3);
        for step in plan.steps() {
            assert_eq!(step.item_ids().len(), 1, "{step:?}");
        }
        let moves = plan
            .steps()
            .iter()
            .filter(|step| matches!(step.kind(), StepKind::Move { .. }))
            .count();
        assert_eq!(moves, 2);
    }

    #[test]
    fn dry_run_renders_a_move_step_on_one_line() {
        let scan = move_scan();
        let plan = Plan::from_selection(&scan, &ids(&[2]), &[move_to(0, "/mnt/data/VMs")]).unwrap();
        assert_eq!(
            plan.dry_run(),
            [
                "1. uv cache clean --cache-dir /home/ana/.cache/uv".to_string(),
                "2. cp --no-dereference --no-target-directory --no-clobber --sparse=auto \
                 --preserve=timestamps -- /home/ana/vm/win11.qcow2 /mnt/data/VMs/win11.qcow2 \
                 && sync --data -- /mnt/data/VMs/win11.qcow2 \
                 && cmp --silent -- /home/ana/vm/win11.qcow2 /mnt/data/VMs/win11.qcow2 \
                 && rm -- /home/ana/vm/win11.qcow2"
                    .to_string(),
            ]
        );
    }

    #[test]
    fn a_move_of_an_item_no_movable_detector_found_is_refused() {
        let scan = scan(vec![
            movable("/home/ana/models/llama.gguf", "ollama", 10),
            movable("/home/ana/vm/a.qcow2", "vm-image", 10),
        ]);
        let refused = Plan::from_selection(
            &scan,
            &[],
            &[move_to(1, "/mnt/data"), move_to(0, "/mnt/data")],
        );
        assert_eq!(refused, Err(PlanError::MoveNotAllowed { id: ItemId(0) }));
        assert_eq!(
            PlanError::MoveNotAllowed { id: ItemId(0) }.to_string(),
            "Item 0 cannot be moved: only a VM image or a large file can"
        );
    }

    #[test]
    fn a_move_refuses_an_unknown_or_unavailable_item_and_an_unsafe_source() {
        let mut unavailable = movable("/home/ana/vm/b.qcow2", "vm-image", 10);
        unavailable.unavailable = Some("missing tool");
        let scan = scan(vec![movable("/mnt/data", "large-file", 10), unavailable]);
        assert_eq!(
            Plan::from_selection(&scan, &[], &[move_to(7, "/mnt/backup")]),
            Err(PlanError::UnknownItem(ItemId(7)))
        );
        assert_eq!(
            Plan::from_selection(&scan, &[], &[move_to(1, "/mnt/backup")]),
            Err(PlanError::Unavailable { item: ItemId(1) })
        );
        assert_eq!(
            Plan::from_selection(&scan, &[], &[move_to(0, "/mnt/backup")]),
            Err(PlanError::UnsafeRemovePath {
                item: ItemId(0),
                path: "/mnt/data".to_string(),
                reason: UnsafePath::MountRoot,
            })
        );
    }

    /// Asserts that moving Item 0 of [`move_scan`] into `target_dir` builds
    /// no Plan and is refused as an unsafe target for `reason`.
    fn assert_unsafe_target(target_dir: &str, reason: UnsafePath) {
        let scan = move_scan();
        let refused = Plan::from_selection(&scan, &[], &[move_to(0, target_dir)]);
        assert_eq!(
            refused,
            Err(PlanError::UnsafeMoveTarget {
                id: ItemId(0),
                reason,
            }),
            "{target_dir}"
        );
    }

    #[test]
    fn a_move_into_a_relative_folder_is_refused() {
        assert_unsafe_target("mnt/data", UnsafePath::Relative);
        assert_unsafe_target("./data", UnsafePath::Relative);
        assert_eq!(
            PlanError::UnsafeMoveTarget {
                id: ItemId(0),
                reason: UnsafePath::Relative,
            }
            .to_string(),
            "Item 0 cannot be moved into that folder: it is not absolute"
        );
    }

    #[test]
    fn a_move_into_a_folder_with_a_parent_component_is_refused() {
        assert_unsafe_target("/mnt/data/../backup", UnsafePath::ParentComponent);
        assert_unsafe_target("/mnt/data/..", UnsafePath::ParentComponent);
    }

    #[test]
    fn a_move_into_a_folder_with_a_dot_component_is_refused() {
        assert_unsafe_target("/mnt/./data", UnsafePath::NotCanonical);
        assert_unsafe_target("/mnt/data/.", UnsafePath::NotCanonical);
    }

    #[test]
    fn a_move_into_a_non_canonical_folder_is_refused() {
        assert_unsafe_target("/mnt/data/", UnsafePath::NotCanonical);
        assert_unsafe_target("/mnt//data", UnsafePath::NotCanonical);
    }

    #[test]
    fn a_move_into_a_folder_with_shell_syntax_is_refused() {
        for target in [
            "/mnt/a;b",
            "/mnt/$(id)",
            "/mnt/a|b",
            "/mnt/a>b",
            "/mnt/`id`",
        ] {
            assert_unsafe_target(target, UnsafePath::ShellSyntax);
        }
        assert_eq!(UnsafePath::ShellSyntax.to_string(), "it holds shell syntax");
        assert_eq!(
            serde_json::to_string(&UnsafePath::ShellSyntax).unwrap(),
            r#""shell-syntax""#
        );
    }

    #[test]
    fn a_move_onto_or_into_its_own_source_is_refused() {
        let scan = move_scan();
        for target in [
            "/home/ana/vm",
            "/home/ana/vm/win11.qcow2",
            "/home/ana/vm/win11.qcow2/inner",
        ] {
            assert_eq!(
                Plan::from_selection(&scan, &[], &[move_to(0, target)]),
                Err(PlanError::MoveOntoSource { id: ItemId(0) }),
                "{target}"
            );
        }
        assert_eq!(
            PlanError::MoveOntoSource { id: ItemId(0) }.to_string(),
            "Item 0 would be moved onto itself or into itself"
        );
    }

    #[test]
    fn an_item_both_selected_and_moved_is_refused() {
        let scan = move_scan();
        let refused = Plan::from_selection(&scan, &ids(&[0, 2]), &[move_to(0, "/mnt/data/VMs")]);
        assert_eq!(refused, Err(PlanError::MovedAndRemoved { id: ItemId(0) }));
        assert_eq!(
            PlanError::MovedAndRemoved { id: ItemId(0) }.to_string(),
            "Item 0 is both selected for removal and to be moved"
        );
    }

    #[test]
    fn two_moves_to_one_destination_are_refused() {
        let scan = scan(vec![
            movable("/home/ana/vm/a.qcow2", "vm-image", 10),
            movable("/home/ana/old/a.qcow2", "large-file", 10),
        ]);
        let refused = Plan::from_selection(
            &scan,
            &[],
            &[move_to(0, "/mnt/data"), move_to(1, "/mnt/data")],
        );
        assert_eq!(
            refused,
            Err(PlanError::DuplicateMoveDestination {
                destination: PathBuf::from("/mnt/data/a.qcow2"),
            })
        );
        assert_eq!(
            Plan::from_selection(
                &scan,
                &[],
                &[move_to(0, "/mnt/data"), move_to(0, "/mnt/data")],
            ),
            Err(PlanError::DuplicateMoveDestination {
                destination: PathBuf::from("/mnt/data/a.qcow2"),
            })
        );
        assert_eq!(
            PlanError::DuplicateMoveDestination {
                destination: PathBuf::from("/mnt/data/a.qcow2"),
            }
            .to_string(),
            "two moves would write to \"/mnt/data/a.qcow2\""
        );
    }

    #[test]
    fn no_clean_method_can_run_a_move_argv() {
        for argv in move_argvs("/home/ana/vm/a.qcow2", "/mnt/data/a.qcow2") {
            assert!(!is_listed(&argv), "{argv:?}");
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            let scan = scan(vec![movable("/home/ana/vm/a.qcow2", "vm-image", 10)]);
            let scan = ScanResult::new(
                PathBuf::from(HOME),
                scan.mount_points().to_vec(),
                vec![Item {
                    clean: tool(&refs),
                    ..scan.item(ItemId(0)).unwrap().clone()
                }],
            );
            assert!(matches!(
                Plan::from_selection(&scan, &ids(&[0]), &[]),
                Err(PlanError::UnlistedProgram { .. })
            ));
        }
    }

    #[test]
    fn movable_detectors_are_the_vm_image_and_large_file_ids() {
        use crate::detectors::{large_file, vm_image};
        assert_eq!(MOVABLE_DETECTORS, [vm_image::ID, large_file::ID]);
    }
}
