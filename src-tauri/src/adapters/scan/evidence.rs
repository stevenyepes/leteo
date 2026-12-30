//! The I/O half of a directory's evidence: what kind each child is, the
//! mtimes and bounded contents the registry asks for, and the project context
//! (its repository and makepkg build directory) it belongs to.
//!
//! Every stat here is an lstat (`DirEntry::metadata` or
//! `fs::symlink_metadata`), so a symlink is reported as one and never
//! followed. A file is read only when its lstat says it is a regular file, and
//! again once it is open; every read stops at [`MAX_READ_BYTES`] and is
//! decoded lossily. What the text means is for `leteo_core` to decide.
//!
//! A linked worktree's `gitdir` may live on another filesystem. Stat-ing it
//! and reading its `logs/HEAD` reads that filesystem; it never walks it.

use std::collections::BTreeSet;
use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use leteo_core::adapters::git;
use leteo_core::adapters::pins::PIN_FILES;
use leteo_core::detectors::{files_of_interest_with, files_to_read_with, toolchains, Detector};
use leteo_core::domain::{DirEvidence, EntryKind, ProjectContext, Settings, MAX_READ_BYTES};

/// [`MAX_READ_BYTES`] as a byte count for `Read::take` and `Seek`.
const READ_BOUND: u64 = MAX_READ_BYTES as u64;

// `open(2)` flags, from the Linux uapi headers: `include/uapi/asm-generic/
// fcntl.h`, which x86, riscv and loongarch use, and
// `arch/arm{,64}/include/uapi/asm/fcntl.h`, which move `O_NOFOLLOW`. Spelled
// out here so std is enough; the tests of `read_bounded` prove them on the
// platform that runs them.
/// `O_NONBLOCK`: opening a FIFO returns at once instead of waiting for a writer.
#[cfg(any(
    target_arch = "x86_64",
    target_arch = "x86",
    target_arch = "riscv64",
    target_arch = "loongarch64",
    target_arch = "aarch64",
    target_arch = "arm"
))]
const O_NONBLOCK: i32 = 0o4000;
/// `O_NOFOLLOW`: opening a symlink fails with `ELOOP`.
#[cfg(any(
    target_arch = "x86_64",
    target_arch = "x86",
    target_arch = "riscv64",
    target_arch = "loongarch64"
))]
const O_NOFOLLOW: i32 = 0o400000;
/// `O_NOFOLLOW`: opening a symlink fails with `ELOOP`.
#[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
const O_NOFOLLOW: i32 = 0o100000;
#[cfg(not(any(
    target_arch = "x86_64",
    target_arch = "x86",
    target_arch = "riscv64",
    target_arch = "loongarch64",
    target_arch = "aarch64",
    target_arch = "arm"
)))]
compile_error!("O_NOFOLLOW and O_NONBLOCK are not spelled out for this target_arch");

/// The file names a Scan records something about. Computed once per Scan,
/// not once per directory.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
    /// Names whose mtime is recorded in [`DirEvidence::mtimes`].
    pub files_of_interest: BTreeSet<&'static str>,
    /// Names whose first [`MAX_READ_BYTES`] are read into
    /// [`DirEvidence::contents`].
    pub files_to_read: BTreeSet<&'static str>,
    /// The home directory whose version managers' installed versions have
    /// their mtimes recorded in [`DirEvidence::dir_mtimes`]; `None` for none.
    pub versions_under: Option<PathBuf>,
}

impl Wanted {
    /// Every name some detector in `registry` asks for.
    pub fn from_registry(registry: &'static [Detector]) -> Self {
        Self {
            files_of_interest: files_of_interest_with(registry),
            files_to_read: files_to_read_with(registry),
            versions_under: None,
        }
    }

    /// `self`, also recording when each toolchain version under `home` was
    /// installed.
    ///
    /// Only those directories' mtimes are recorded, not every child
    /// directory's as D88 describes: the build output detectors read the same
    /// map for staleness, so filling it for them decides what is pre-selected.
    pub fn with_versions_under(mut self, home: &Path) -> Self {
        self.versions_under = Some(home.to_path_buf());
        self
    }

    /// Whether the mtimes of `dir`'s child directories are recorded.
    pub fn wants_dirs_of(&self, dir: &Path) -> bool {
        self.versions_under
            .as_deref()
            .is_some_and(|home| toolchains::holds_versions(dir, home))
    }

    /// What a full Scan reads: [`from_registry`](Self::from_registry), plus
    /// the [`PIN_FILES`] the Scan's pin index is built from. A rescan keeps
    /// the Scan's index, so it uses `from_registry` and reads no pin file.
    pub fn for_scan(registry: &'static [Detector]) -> Self {
        let mut wanted = Self::from_registry(registry);
        wanted.files_to_read.extend(PIN_FILES);
        wanted
    }

    /// Whether a file with this name has its mtime recorded or its contents
    /// read.
    pub fn wants(&self, name: &str) -> bool {
        self.files_of_interest.contains(name) || self.files_to_read.contains(name)
    }
}

/// What an entry is, from its lstat metadata: a symlink stays a symlink.
pub fn entry_kind(meta: &Metadata) -> EntryKind {
    let kind = meta.file_type();
    if kind.is_symlink() {
        EntryKind::Symlink
    } else if kind.is_dir() {
        EntryKind::Dir
    } else if kind.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

/// Records what `wanted` asks about one child of `evidence.path`, from its
/// lstat metadata. It does not add the child to [`DirEvidence::entries`].
///
/// Only a regular file is recorded: its mtime when its name is of interest,
/// and its first [`MAX_READ_BYTES`] when its name is to be read. A file that
/// cannot be read is left out of [`DirEvidence::contents`].
pub fn note_file(evidence: &mut DirEvidence, name: &str, meta: &Metadata, wanted: &Wanted) {
    if entry_kind(meta) != EntryKind::File {
        return;
    }
    if wanted.files_of_interest.contains(name) {
        evidence.mtimes.insert(name.to_owned(), meta.mtime());
    }
    if wanted.files_to_read.contains(name) {
        if let Ok(text) = read_bounded(&evidence.path.join(name), Part::Head) {
            evidence.contents.insert(name.to_owned(), text);
        }
    }
}

/// The entries [`child_context`] reads from a directory's listing: a context
/// built without listing a directory needs these and no other.
pub const CONTEXT_MARKERS: [&str; 2] = [".git", PKGBUILD];

/// The file that makes a directory a makepkg build directory.
const PKGBUILD: &str = "PKGBUILD";

/// The project context of the directory `evidence` describes, when it differs
/// from its parent's: `None` when the directory holds neither a `.git` nor a
/// `PKGBUILD`, so it keeps `parent`.
///
/// A regular file named `PKGBUILD` makes the directory the
/// [`pkgbuild_dir`](ProjectContext::pkgbuild_dir) and changes nothing else, so
/// it stays in `parent`'s repository. A new repository keeps `parent`'s
/// `pkgbuild_dir`: makepkg checks sources out as repositories below `src/`.
///
/// A `.git` directory makes the directory a repository root. A `.git` file
/// makes it a linked checkout: its `gitdir:` path, resolved against the
/// directory, names the main repository ([`git::main_repo`]) and is
/// [`gitdir_missing`](ProjectContext::gitdir_missing) when it does not exist. The last
/// commit time comes from the tail of the gitdir's `logs/HEAD`. A `.git`
/// symlink is not followed and counts as no `.git`.
pub fn child_context(
    parent: &ProjectContext,
    evidence: &DirEvidence,
    settings: &Settings,
    home: &Path,
) -> Option<ProjectContext> {
    let dir = &evidence.path;
    let mut context = if evidence.has_dir(".git") {
        ProjectContext {
            last_commit_at: last_commit_at(&dir.join(".git")),
            ..ProjectContext::default()
        }
    } else if evidence.has_file(".git") {
        linked_checkout(dir)
    } else if evidence.has_file(PKGBUILD) {
        return Some(ProjectContext {
            pkgbuild_dir: Some(dir.clone()),
            ..parent.clone()
        });
    } else {
        return None;
    };
    context.repo_root = Some(dir.clone());
    context.under_agent_checkout =
        parent.under_agent_checkout || settings.is_agent_checkout(dir, home);
    context.pkgbuild_dir = if evidence.has_file(PKGBUILD) {
        Some(dir.clone())
    } else {
        parent.pkgbuild_dir.clone()
    };
    Some(context)
}

/// The context a `.git` file gives `dir`. A `.git` file that cannot be read
/// or has no `gitdir:` line tells nothing beyond the repository root.
fn linked_checkout(dir: &Path) -> ProjectContext {
    let text = read_regular(&dir.join(".git"), Part::Head);
    let Some(gitdir) = text.as_deref().and_then(git::gitdir).map(|p| dir.join(p)) else {
        return ProjectContext::default();
    };
    ProjectContext {
        worktree_of: git::main_repo(&gitdir),
        gitdir_missing: is_missing(&gitdir),
        last_commit_at: last_commit_at(&gitdir),
        ..ProjectContext::default()
    }
}

/// The time of the last reflog entry in `<gitdir>/logs/HEAD`, read from its
/// last [`MAX_READ_BYTES`].
fn last_commit_at(gitdir: &Path) -> Option<i64> {
    let tail = read_regular(&gitdir.join("logs").join("HEAD"), Part::Tail)?;
    git::last_line(&tail).and_then(git::reflog_time)
}

/// Whether nothing is at `path`, without following a symlink there. A path
/// that cannot be checked for another reason (say, permission) is not
/// missing.
fn is_missing(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(_) => false,
        Err(e) => matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        ),
    }
}

/// Which end of a file [`read_bounded`] reads.
#[derive(Debug, Clone, Copy)]
pub(super) enum Part {
    /// The first [`MAX_READ_BYTES`].
    Head,
    /// The last [`MAX_READ_BYTES`]; the first line may be cut.
    Tail,
}

/// [`read_bounded`] for a path not yet lstat-ed: `None` unless it is a
/// regular file, so a symlink, FIFO or device is never opened.
fn read_regular(path: &Path, part: Part) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    read_bounded(path, part).ok()
}

/// At most [`MAX_READ_BYTES`] of a file whose lstat said it is a regular
/// file, decoded lossily. The path may be swapped after that lstat, so it is
/// opened with `O_NOFOLLOW`, which fails on a symlink rather than read its
/// target, and `O_NONBLOCK`, which returns at once on a FIFO rather than wait
/// for a writer the cancel flag cannot interrupt. It then checks again once
/// open that it holds a regular file, whose reads `O_NONBLOCK` leaves as they
/// were.
pub(super) fn read_bounded(path: &Path, part: Part) -> io::Result<String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    if let Part::Tail = part {
        file.seek(SeekFrom::Start(meta.len().saturating_sub(READ_BOUND)))?;
    }
    let mut bytes = Vec::new();
    file.take(READ_BOUND).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use leteo_core::domain::Entry;

    const OLD: &str = "0000000000000000000000000000000000000000";
    const NEW: &str = "3f2a9c1e5b7d4a6f8e0c2b4d6f8a0c2e4b6d8f0a";

    /// A new, empty directory under the temp dir. Fixtures are never deleted.
    fn fixture() -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("leteo-scan-{}-{nanos}-{n}", std::process::id()));
        fs::create_dir_all(&dir).expect("could not create the fixture");
        dir
    }

    fn write(path: &Path, contents: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("could not create the parent");
        }
        fs::write(path, contents).expect("could not write the file");
    }

    fn reflog_line(seconds: i64) -> String {
        format!("{OLD} {NEW} Ann Example <a@example.com> {seconds} +0200\tcommit: x\n")
    }

    /// Lists `dir` as the walker does: one `DirEntry::metadata` per child.
    fn evidence_of(dir: &Path, wanted: &Wanted) -> DirEvidence {
        let mut evidence = DirEvidence {
            path: dir.to_path_buf(),
            ..DirEvidence::default()
        };
        for entry in fs::read_dir(dir).expect("could not list the fixture") {
            let entry = entry.expect("could not read an entry");
            let meta = entry.metadata().expect("could not lstat an entry");
            let name = entry.file_name().into_string().expect("non-UTF-8 name");
            note_file(&mut evidence, &name, &meta, wanted);
            evidence.entries.push(Entry {
                name,
                kind: entry_kind(&meta),
            });
        }
        evidence
    }

    fn context_of(dir: &Path) -> Option<ProjectContext> {
        let evidence = evidence_of(dir, &Wanted::default());
        child_context(
            &ProjectContext::default(),
            &evidence,
            &Settings::default(),
            Path::new("/nonexistent-home"),
        )
    }

    fn kind_of(evidence: &DirEvidence, name: &str) -> Option<EntryKind> {
        evidence
            .entries
            .iter()
            .find(|e| e.name == name)
            .map(|e| e.kind)
    }

    #[test]
    fn a_git_directory_makes_a_repo_root() {
        let repo = fixture();
        write(
            &repo.join(".git/logs/HEAD"),
            reflog_line(1_700_000_000).as_bytes(),
        );

        let context = context_of(&repo).expect("a .git directory starts a context");
        assert_eq!(context.repo_root, Some(repo));
        assert_eq!(context.worktree_of, None);
        assert!(!context.gitdir_missing);
        assert_eq!(context.last_commit_at, Some(1_700_000_000));
    }

    #[test]
    fn a_directory_without_git_keeps_its_parents_context() {
        let dir = fixture();
        fs::create_dir(dir.join("src")).expect("could not create src");
        assert_eq!(context_of(&dir), None);
    }

    #[test]
    fn a_git_file_pointing_at_a_missing_gitdir_is_prunable() {
        let root = fixture();
        let checkout = root.join("wt");
        let gitdir = root.join("main/.git/worktrees/gone");
        write(
            &checkout.join(".git"),
            format!("gitdir: {}\n", gitdir.display()).as_bytes(),
        );

        let context = context_of(&checkout).expect("a .git file starts a context");
        assert_eq!(context.repo_root, Some(checkout));
        assert_eq!(context.worktree_of, Some(root.join("main")));
        assert!(context.gitdir_missing);
        assert_eq!(context.last_commit_at, None);
    }

    #[test]
    fn a_git_file_takes_the_last_commit_from_its_gitdir_reflog() {
        let root = fixture();
        let checkout = root.join("wt");
        let gitdir = root.join("main/.git/worktrees/wt");
        let log = format!(
            "{}{}",
            reflog_line(1_700_000_000),
            reflog_line(1_712_345_678)
        );
        write(&gitdir.join("logs/HEAD"), log.as_bytes());
        write(
            &checkout.join(".git"),
            format!("gitdir: {}\n", gitdir.display()).as_bytes(),
        );

        let context = context_of(&checkout).expect("a .git file starts a context");
        assert_eq!(context.worktree_of, Some(root.join("main")));
        assert!(!context.gitdir_missing);
        assert_eq!(context.last_commit_at, Some(1_712_345_678));
    }

    #[test]
    fn a_relative_gitdir_resolves_against_the_checkout() {
        let root = fixture();
        let checkout = root.join("wt");
        write(
            &root.join("main/.git/worktrees/wt/logs/HEAD"),
            reflog_line(1_700_000_001).as_bytes(),
        );
        write(
            &checkout.join(".git"),
            b"gitdir: ../main/.git/worktrees/wt\n",
        );

        let context = context_of(&checkout).expect("a .git file starts a context");
        assert!(!context.gitdir_missing);
        assert_eq!(context.last_commit_at, Some(1_700_000_001));
    }

    #[test]
    fn only_the_tail_of_a_long_reflog_is_read() {
        let repo = fixture();
        let mut log = reflog_line(1_600_000_000).repeat(MAX_READ_BYTES / 64 + 1);
        log.push_str(&reflog_line(1_700_000_002));
        assert!(log.len() > 2 * MAX_READ_BYTES);
        write(&repo.join(".git/logs/HEAD"), log.as_bytes());

        let context = context_of(&repo).expect("a .git directory starts a context");
        assert_eq!(context.last_commit_at, Some(1_700_000_002));
    }

    #[test]
    fn a_new_context_under_an_agent_checkout_root_says_so() {
        let root = fixture();
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".git")).expect("could not create .git");
        let settings = Settings {
            agent_checkout_roots: vec![root.display().to_string()],
            ..Settings::default()
        };
        let evidence = evidence_of(&repo, &Wanted::default());
        let context = child_context(
            &ProjectContext::default(),
            &evidence,
            &settings,
            Path::new("/nonexistent-home"),
        )
        .expect("a .git directory starts a context");
        assert!(context.under_agent_checkout);
        assert!(
            !context_of(&repo)
                .expect("a .git directory starts a context")
                .under_agent_checkout
        );
    }

    #[test]
    fn a_cachedir_tag_over_64_kib_is_read_only_up_to_the_bound() {
        let dir = fixture();
        let mut tag = b"Signature: 8a477f597d28d172789f06886806bc55\n".to_vec();
        tag.resize(MAX_READ_BYTES + 4096, b'#');
        write(&dir.join("CACHEDIR.TAG"), &tag);
        let wanted = Wanted {
            files_to_read: BTreeSet::from(["CACHEDIR.TAG"]),
            ..Wanted::default()
        };

        let evidence = evidence_of(&dir, &wanted);
        let content = evidence.content("CACHEDIR.TAG").expect("the tag is read");
        assert_eq!(content.len(), MAX_READ_BYTES);
        assert!(content.starts_with("Signature: 8a477f597d28d172789f06886806bc55"));
    }

    #[test]
    fn a_file_of_interest_records_its_mtime() {
        let dir = fixture();
        write(&dir.join("Cargo.lock"), b"# lock\n");
        write(&dir.join("other"), b"x");
        let wanted = Wanted {
            files_of_interest: BTreeSet::from(["Cargo.lock"]),
            ..Wanted::default()
        };

        let evidence = evidence_of(&dir, &wanted);
        let expected = fs::symlink_metadata(dir.join("Cargo.lock"))
            .expect("could not lstat the lock")
            .mtime();
        assert_eq!(evidence.mtime("Cargo.lock"), Some(expected));
        assert_eq!(evidence.mtime("other"), None);
        assert_eq!(evidence.content("Cargo.lock"), None);
        assert_eq!(kind_of(&evidence, "Cargo.lock"), Some(EntryKind::File));
    }

    #[test]
    fn a_symlink_child_is_a_symlink_and_is_not_followed() {
        let dir = fixture();
        let target = fixture();
        write(
            &target.join("CACHEDIR.TAG"),
            b"Signature: 8a477f597d28d172789f06886806bc55\n",
        );
        symlink(&target, dir.join("link")).expect("could not link the dir");
        symlink(target.join("CACHEDIR.TAG"), dir.join("CACHEDIR.TAG"))
            .expect("could not link the tag");
        fs::create_dir(dir.join("sub")).expect("could not create sub");
        let wanted = Wanted {
            files_to_read: BTreeSet::from(["CACHEDIR.TAG"]),
            files_of_interest: BTreeSet::from(["CACHEDIR.TAG"]),
            ..Wanted::default()
        };

        let evidence = evidence_of(&dir, &wanted);
        assert_eq!(kind_of(&evidence, "link"), Some(EntryKind::Symlink));
        assert_eq!(kind_of(&evidence, "CACHEDIR.TAG"), Some(EntryKind::Symlink));
        assert_eq!(kind_of(&evidence, "sub"), Some(EntryKind::Dir));
        assert_eq!(evidence.content("CACHEDIR.TAG"), None);
        assert_eq!(evidence.mtime("CACHEDIR.TAG"), None);
    }

    #[test]
    fn a_scan_reads_a_regular_pin_file() {
        let dir = fixture();
        write(&dir.join(".nvmrc"), b"lts/iron\n");

        let evidence = evidence_of(&dir, &Wanted::for_scan(&[]));
        assert_eq!(evidence.content(".nvmrc"), Some("lts/iron\n"));
        assert_eq!(kind_of(&evidence, ".nvmrc"), Some(EntryKind::File));
    }

    #[test]
    fn a_scan_does_not_follow_a_symlinked_pin_file() {
        let dir = fixture();
        let target = fixture();
        write(&target.join(".tool-versions"), b"nodejs 20.11.1\n");
        symlink(target.join(".tool-versions"), dir.join(".tool-versions"))
            .expect("could not link the pin file");

        let evidence = evidence_of(&dir, &Wanted::for_scan(&[]));
        assert_eq!(
            kind_of(&evidence, ".tool-versions"),
            Some(EntryKind::Symlink)
        );
        assert_eq!(evidence.content(".tool-versions"), None);
    }

    #[test]
    fn a_rescan_does_not_read_pin_files() {
        assert!(PIN_FILES
            .iter()
            .all(|name| !Wanted::from_registry(&[]).wants(name)));
    }

    #[test]
    fn a_git_symlink_is_not_followed() {
        let repo = fixture();
        let real = fixture();
        fs::create_dir(real.join(".git")).expect("could not create .git");
        symlink(real.join(".git"), repo.join(".git")).expect("could not link .git");
        assert_eq!(context_of(&repo), None);
    }

    #[test]
    fn a_fifo_child_is_other_and_never_opened() {
        let dir = fixture();
        let fifo = dir.join("CACHEDIR.TAG");
        let made = std::process::Command::new("/usr/bin/mkfifo")
            .arg(&fifo)
            .status()
            .expect("could not run mkfifo");
        assert!(made.success());
        let wanted = Wanted {
            files_to_read: BTreeSet::from(["CACHEDIR.TAG"]),
            ..Wanted::default()
        };

        let evidence = evidence_of(&dir, &wanted);
        assert_eq!(kind_of(&evidence, "CACHEDIR.TAG"), Some(EntryKind::Other));
        assert_eq!(evidence.content("CACHEDIR.TAG"), None);
    }

    #[test]
    fn read_bounded_refuses_a_symlink() {
        let dir = fixture();
        write(&dir.join("target"), b"nodejs 20.11.1\n");
        symlink(dir.join("target"), dir.join(".tool-versions")).expect("could not link");

        let read = read_bounded(&dir.join(".tool-versions"), Part::Head);
        assert!(read.is_err(), "the link target was read: {read:?}");
    }

    #[test]
    fn read_bounded_does_not_block_on_a_fifo() {
        let dir = fixture();
        let fifo = dir.join(".nvmrc");
        let made = match std::process::Command::new("mkfifo").arg(&fifo).status() {
            Ok(status) => status,
            Err(e) => {
                eprintln!("SKIPPED read_bounded_does_not_block_on_a_fifo: cannot run mkfifo ({e})");
                return;
            }
        };
        assert!(made.success(), "mkfifo failed");

        let (sent, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sent.send(read_bounded(&fifo, Part::Head).is_err());
        });
        let refused = received
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("read_bounded blocked on a FIFO");
        assert!(refused, "a FIFO was read as a regular file");
    }

    #[test]
    fn a_worktree_of_a_non_utf8_main_is_grouped_as_a_repo() {
        use leteo_core::domain::ProjectGroup;
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let project = ProjectContext {
            repo_root: Some(PathBuf::from("/p/wt")),
            worktree_of: Some(PathBuf::from(OsStr::from_bytes(b"/p/m\xffain"))),
            ..ProjectContext::default()
        };
        assert_eq!(
            ProjectGroup::of(&project),
            Some(ProjectGroup::Repo {
                repo_root: PathBuf::from("/p/wt")
            })
        );
    }
}
