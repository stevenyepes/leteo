//! Test-only: an in-memory directory tree and a pure walk over it.
//!
//! The walk drives the detectors the way the scan engine in `src-tauri` will:
//! one [`DirEvidence`] per directory, [`visit_enabled`] against the parent's
//! evidence, and one [`Item`] per claimed subtree. It decides descent and
//! sizing only through [`visit_enabled`] and [`may_enter`], so its tests pin the
//! rule the engine shares. The tree is plain data, so no test here touches the
//! real filesystem, clock or environment.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::cache_remainder::CacheEntry;
use super::walk::{may_enter, visit_enabled, Visit};
use super::{nested_dirs, union_over, Candidate, Claim, Detector, FileEntry};
use crate::adapters::pins::{indexes_pins_at, pins_of, PIN_FILES};
use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, Item, PinIndex, ProjectContext};

/// The home directory of [`matches_at`] and [`item_at`].
pub const HOME: &str = "/home/ana";

/// Whether `detector` matches a bare directory at `path`, with [`HOME`] as
/// the home directory, no parent and no project.
pub fn matches_at(detector: &Detector, path: &str) -> bool {
    let dir = DirEvidence {
        path: PathBuf::from(path),
        ..DirEvidence::default()
    };
    let (project, host) = (ProjectContext::default(), HostContext::default());
    detector.matches(&Candidate {
        dir: &dir,
        parent: None,
        grandparent: None,
        project: &project,
        home: Path::new(HOME),
        host: &host,
    })
}

/// The Item `detector` makes of `dir`, measured at `size_bytes`, on `host`,
/// with [`HOME`] as the home directory, no parent and no project. Unlike a
/// scan, it does not check that the detector matches.
pub fn item_at(
    detector: &'static Detector,
    dir: &DirEvidence,
    host: &HostContext,
    size_bytes: u64,
) -> Item {
    item_in(detector, dir, None, None, host, size_bytes)
}

/// [`item_at`], with `parent` as the directory's parent.
pub fn item_beside(
    detector: &'static Detector,
    dir: &DirEvidence,
    parent: &DirEvidence,
    host: &HostContext,
    size_bytes: u64,
) -> Item {
    item_in(detector, dir, Some(parent), None, host, size_bytes)
}

/// [`item_beside`], with `grandparent` as the parent's parent.
pub fn item_below(
    detector: &'static Detector,
    dir: &DirEvidence,
    parent: &DirEvidence,
    grandparent: &DirEvidence,
    host: &HostContext,
    size_bytes: u64,
) -> Item {
    item_in(
        detector,
        dir,
        Some(parent),
        Some(grandparent),
        host,
        size_bytes,
    )
}

fn item_in(
    detector: &'static Detector,
    dir: &DirEvidence,
    parent: Option<&DirEvidence>,
    grandparent: Option<&DirEvidence>,
    host: &HostContext,
    size_bytes: u64,
) -> Item {
    let project = ProjectContext::default();
    let claim = Claim {
        detector,
        candidate: Candidate {
            dir,
            parent,
            grandparent,
            project: &project,
            home: Path::new(HOME),
            host,
        },
    };
    claim.item(size_bytes)
}

/// The device the root of every [`Tree`] lives on.
const ROOT_DEV: u64 = 1;

#[derive(Debug, Clone)]
enum Node {
    Dir {
        dev: u64,
        mtime: Option<i64>,
    },
    File {
        size: u64,
        content: Option<String>,
        mtime: Option<i64>,
    },
    Symlink,
}

impl Node {
    fn kind(&self) -> EntryKind {
        match self {
            Self::Dir { .. } => EntryKind::Dir,
            Self::File { .. } => EntryKind::File,
            Self::Symlink => EntryKind::Symlink,
        }
    }

    /// The device the node lives on: a directory's own, or else that of the
    /// directory holding it, `parent_dev`.
    fn dev(&self, parent_dev: u64) -> u64 {
        match self {
            Self::Dir { dev, .. } => *dev,
            Self::File { .. } | Self::Symlink => parent_dev,
        }
    }
}

/// A directory tree held in memory, keyed by path relative to `root`; the
/// empty path is the root itself, on [`ROOT_DEV`].
///
/// Built by chaining: declaring a path creates its missing ancestors as
/// directories, and a directory sits on its parent's device unless declared
/// with [`Tree::dir_on`]. A subtree sits in the project passed to
/// [`Tree::scan`] unless declared with [`Tree::project`].
#[derive(Debug)]
pub struct Tree {
    root: PathBuf,
    nodes: BTreeMap<PathBuf, Node>,
    projects: BTreeMap<PathBuf, ProjectContext>,
}

impl Tree {
    /// An empty tree rooted at `root`.
    pub fn new(root: &str) -> Self {
        Self {
            root: PathBuf::from(root),
            nodes: BTreeMap::from([(
                PathBuf::new(),
                Node::Dir {
                    dev: ROOT_DEV,
                    mtime: None,
                },
            )]),
            projects: BTreeMap::new(),
        }
    }

    /// A directory on its parent's device.
    pub fn dir(mut self, rel: &str) -> Self {
        self.ensure_dir(Path::new(rel));
        self
    }

    /// A directory on device `dev`; what is declared beneath it inherits it.
    pub fn dir_on(self, rel: &str, dev: u64) -> Self {
        self.insert(rel, Node::Dir { dev, mtime: None })
    }

    /// A regular file of `size` bytes whose contents no test reads.
    pub fn file(self, rel: &str, size: u64) -> Self {
        let node = Node::File {
            size,
            content: None,
            mtime: None,
        };
        self.insert(rel, node)
    }

    /// A regular file holding `content`, sized by its length.
    pub fn file_with(self, rel: &str, content: &str) -> Self {
        let node = Node::File {
            size: content.len() as u64,
            content: Some(content.to_string()),
            mtime: None,
        };
        self.insert(rel, node)
    }

    /// Sets the modification time, in Unix seconds, of a file or directory
    /// declared earlier.
    pub fn mtime(mut self, rel: &str, at: i64) -> Self {
        match self.nodes.get_mut(Path::new(rel)) {
            Some(Node::File { mtime, .. } | Node::Dir { mtime, .. }) => *mtime = Some(at),
            _ => panic!("{rel} is not a declared file or directory"),
        }
        self
    }

    /// The project of the subtree at `rel`, a directory created if missing.
    /// A walk gives each directory the project of its nearest declared
    /// ancestor-or-self.
    pub fn project(mut self, rel: &str, ctx: ProjectContext) -> Self {
        self.ensure_dir(Path::new(rel));
        self.projects.insert(PathBuf::from(rel), ctx);
        self
    }

    /// A symlink at `rel` to `target`, declared earlier. A copy of everything
    /// beneath `target` is placed beneath the link — what following it would
    /// reveal — so a walk that followed it would find it.
    pub fn symlink(mut self, rel: &str, target: &str) -> Self {
        let revealed: Vec<(PathBuf, Node)> = self
            .nodes
            .iter()
            .filter_map(|(path, node)| {
                let rest = path.strip_prefix(target).ok()?;
                let below = !rest.as_os_str().is_empty();
                below.then(|| (Path::new(rel).join(rest), node.clone()))
            })
            .collect();
        self = self.insert(rel, Node::Symlink);
        self.nodes.extend(revealed);
        self
    }

    /// Walks the tree from its root and returns one Item per claimed
    /// directory, in path order.
    ///
    /// Each directory's evidence holds contents only for the registry's
    /// `files_to_read` and the [`PIN_FILES`], file mtimes only for its `files_of_interest`, the
    /// mtime of every child directory that has one, and the mtime of every
    /// directory named in its `nested_dirs` inside a child directory, when
    /// the walk may enter both. Each directory sits in
    /// the project declared nearest above it, or else in `project`. A claimed
    /// directory is sized as its whole subtree and nothing inside it is
    /// classified. The walk never follows a symlink, and never enters or sizes
    /// a directory on another device.
    pub fn scan(
        &self,
        registry: &'static [Detector],
        project: &ProjectContext,
        home: &Path,
        host: &HostContext,
    ) -> Vec<Item> {
        self.scan_in(registry, &[("", project.clone())], home, host)
    }

    /// Walks the tree as [`Tree::scan`] does, with every detector whose id is
    /// in `disabled` treated as absent from `registry`.
    pub fn scan_enabled(
        &self,
        registry: &'static [Detector],
        disabled: &[String],
        project: &ProjectContext,
        home: &Path,
        host: &HostContext,
    ) -> Vec<Item> {
        let projects = [("", project.clone())];
        self.walk(registry, disabled, &projects, home, host).items
    }

    /// Walks the tree as [`Tree::scan`] does, with a ProjectContext per
    /// subtree: a directory has the project declared nearest above it with
    /// [`Tree::project`], else the one in `projects` whose relative path is its
    /// longest prefix, component by component, else none.
    pub fn scan_in(
        &self,
        registry: &'static [Detector],
        projects: &[(&str, ProjectContext)],
        home: &Path,
        host: &HostContext,
    ) -> Vec<Item> {
        self.walk(registry, &[], projects, home, host).items
    }

    /// Walks the tree as [`Tree::scan`] does and returns the pin index of
    /// every directory it descends into whose pins
    /// [`indexes_pins_at`] keeps, each keyed by its absolute path (D123). A
    /// claimed directory's pin files are not indexed, nor are those inside
    /// it, which is never offered; nor are those the walk never reaches,
    /// across a device or a symlink.
    pub fn pins(
        &self,
        registry: &'static [Detector],
        project: &ProjectContext,
        home: &Path,
        host: &HostContext,
    ) -> PinIndex {
        self.walk(registry, &[], &[("", project.clone())], home, host)
            .pins
    }

    fn walk(
        &self,
        registry: &'static [Detector],
        disabled: &[String],
        projects: &[(&str, ProjectContext)],
        home: &Path,
        host: &HostContext,
    ) -> Found {
        let mut to_read = union_over(registry, |d| d.files_to_read);
        to_read.extend(PIN_FILES);
        let walk = Walk {
            tree: self,
            registry,
            disabled,
            projects,
            no_project: ProjectContext::default(),
            home,
            host,
            to_read,
            of_interest: union_over(registry, |d| d.files_of_interest),
            nested_of_interest: union_over(registry, nested_dirs),
        };
        let mut found = Found::default();
        walk.visit(Path::new(""), None, None, &mut found);
        found
    }

    /// One [`CacheEntry`] per child directory of `rel` that a walk may
    /// enter, sized as its whole subtree, in path order: what the scan engine
    /// hands [`remainder`](super::cache_remainder::remainder) for `~/.cache`.
    pub fn cache_entries(&self, rel: &str) -> Vec<CacheEntry> {
        let rel = Path::new(rel);
        self.children(rel)
            .filter(|(_, node)| self.may_enter(rel, node))
            .map(|(path, _)| CacheEntry {
                path: self.absolute(path),
                size_bytes: self.size_of(path),
            })
            .collect()
    }

    /// One [`FileEntry`] per regular file a walk from the root reaches,
    /// sized as declared and with its [`mtime`](Self::mtime) if set, in path
    /// order: what the scan engine would hand the
    /// post-passes over files. Like a walk, it never follows a symlink and
    /// never enters a directory on another device.
    pub fn files(&self) -> Vec<FileEntry> {
        let mut files = Vec::new();
        self.files_below(Path::new(""), &mut files);
        files
    }

    fn files_below(&self, rel: &Path, files: &mut Vec<FileEntry>) {
        for (path, node) in self.children(rel) {
            match node {
                Node::File { size, mtime, .. } => files.push(FileEntry {
                    path: self.absolute(path),
                    size_bytes: *size,
                    modified: *mtime,
                }),
                _ if self.may_enter(rel, node) => self.files_below(path, files),
                _ => {}
            }
        }
    }

    fn insert(mut self, rel: &str, node: Node) -> Self {
        let rel = PathBuf::from(rel);
        self.ensure_dir(rel.parent().unwrap());
        self.nodes.insert(rel, node);
        self
    }

    /// Creates `rel` and its missing ancestors as directories, each on its
    /// parent's device, and returns the device `rel` is on.
    fn ensure_dir(&mut self, rel: &Path) -> u64 {
        match self.nodes.get(rel) {
            Some(Node::Dir { dev, .. }) => *dev,
            Some(_) => panic!("{} is not a directory", rel.display()),
            None => {
                let dev = self.ensure_dir(rel.parent().unwrap());
                let node = Node::Dir { dev, mtime: None };
                self.nodes.insert(rel.to_path_buf(), node);
                dev
            }
        }
    }

    fn children<'a>(&'a self, rel: &'a Path) -> impl Iterator<Item = (&'a Path, &'a Node)> {
        self.nodes
            .iter()
            .filter(move |(path, _)| path.parent() == Some(rel))
            .map(|(path, node)| (path.as_path(), node))
    }

    /// The bytes of every regular file below `rel`, without crossing a
    /// symlink or a device.
    fn size_of(&self, rel: &Path) -> u64 {
        self.children(rel)
            .map(|(path, node)| match node {
                Node::File { size, .. } => *size,
                _ if self.may_enter(rel, node) => self.size_of(path),
                _ => 0,
            })
            .sum()
    }

    /// Whether a walk may enter `node`, a child of the directory `rel`,
    /// asked of [`may_enter`] with the root's device as the scan device.
    fn may_enter(&self, rel: &Path, node: &Node) -> bool {
        may_enter(node.kind(), node.dev(self.dev_of(rel)), ROOT_DEV)
    }

    /// The device of the directory `rel`.
    fn dev_of(&self, rel: &Path) -> u64 {
        match self.nodes.get(rel) {
            Some(Node::Dir { dev, .. }) => *dev,
            _ => panic!("{} is not a directory", rel.display()),
        }
    }

    fn absolute(&self, rel: &Path) -> PathBuf {
        if rel.as_os_str().is_empty() {
            self.root.clone()
        } else {
            self.root.join(rel)
        }
    }
}

/// What one walk over a [`Tree`] found: the Items it claimed, in path
/// order, and the pins of every directory it descended into that
/// [`indexes_pins_at`] keeps.
#[derive(Default)]
struct Found {
    items: Vec<Item>,
    pins: PinIndex,
}

/// The ProjectContext in `projects` whose relative path is the longest
/// prefix of `rel`, comparing whole components; `None` when none is.
fn project_for<'p>(
    projects: &'p [(&str, ProjectContext)],
    rel: &Path,
) -> Option<&'p ProjectContext> {
    projects
        .iter()
        .filter(|(prefix, _)| rel.starts_with(prefix))
        .max_by_key(|(prefix, _)| Path::new(prefix).components().count())
        .map(|(_, project)| project)
}

/// One walk over a [`Tree`] with a fixed registry and disabled set.
struct Walk<'a> {
    tree: &'a Tree,
    registry: &'static [Detector],
    disabled: &'a [String],
    projects: &'a [(&'a str, ProjectContext)],
    no_project: ProjectContext,
    home: &'a Path,
    host: &'a HostContext,
    to_read: BTreeSet<&'static str>,
    of_interest: BTreeSet<&'static str>,
    nested_of_interest: BTreeSet<&'static str>,
}

impl<'a> Walk<'a> {
    fn visit(
        &self,
        rel: &Path,
        parent: Option<&DirEvidence>,
        grandparent: Option<&DirEvidence>,
        found: &mut Found,
    ) {
        let dir = self.evidence(rel);
        let candidate = Candidate {
            dir: &dir,
            parent,
            grandparent,
            project: self.project_of(rel),
            home: self.home,
            host: self.host,
        };
        match visit_enabled(self.registry, self.disabled, candidate) {
            Visit::Claimed(claim) => found.items.push(claim.item(self.tree.size_of(rel))),
            Visit::Descend => {
                if indexes_pins_at(&dir.path, self.home) {
                    found.pins.insert(&dir.path, pins_of(&dir));
                }
                for (child, node) in self.tree.children(rel) {
                    if self.tree.may_enter(rel, node) {
                        self.visit(child, Some(&dir), parent, found);
                    }
                }
            }
        }
    }

    /// The project of the nearest declared ancestor-or-self of `rel`, or
    /// else the scan's for `rel`, or else none.
    fn project_of(&self, rel: &Path) -> &ProjectContext {
        rel.ancestors()
            .find_map(|dir| self.tree.projects.get(dir))
            .or_else(|| project_for(self.projects, rel))
            .unwrap_or(&self.no_project)
    }

    fn evidence(&self, rel: &Path) -> DirEvidence {
        let mut ev = DirEvidence {
            path: self.tree.absolute(rel),
            dev: self.tree.dev_of(rel),
            ..DirEvidence::default()
        };
        for (path, node) in self.tree.children(rel) {
            let name = path.file_name().unwrap().to_str().unwrap();
            ev.entries.push(Entry {
                name: name.to_string(),
                kind: node.kind(),
            });
            match node {
                Node::File { content, mtime, .. } => {
                    if let Some(text) = content.as_ref().filter(|_| self.to_read.contains(name)) {
                        ev.contents.insert(name.to_string(), text.clone());
                    }
                    if let Some(at) = mtime.filter(|_| self.of_interest.contains(name)) {
                        ev.mtimes.insert(name.to_string(), at);
                    }
                }
                Node::Dir { mtime, .. } => {
                    if let Some(at) = mtime {
                        ev.dir_mtimes.insert(name.to_string(), *at);
                    }
                    if self.tree.may_enter(rel, node) {
                        self.nested_mtimes(path, name, &mut ev);
                    }
                }
                _ => {}
            }
        }
        ev
    }

    /// Records in `ev` the mtime of each directory inside the child `child`,
    /// named `name`, that is of interest and that the walk may enter.
    fn nested_mtimes(&self, child: &Path, name: &str, ev: &mut DirEvidence) {
        for (path, node) in self.tree.children(child) {
            let inner = path.file_name().unwrap().to_str().unwrap();
            if let Node::Dir {
                mtime: Some(at), ..
            } = node
            {
                if self.nested_of_interest.contains(inner) && self.tree.may_enter(child, node) {
                    ev.nested_dir_mtimes.insert(format!("{name}/{inner}"), *at);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::cache_remainder::{self, remainder, THRESHOLD_BYTES};
    use crate::detectors::scan::{category_result, report, Findings, ReportInput};
    use crate::detectors::{
        bun, cachedir_tag, cargo_git, cargo_registry, cargo_shared_target, cargo_target, chromium,
        composer, conda_env, conda_pkgs, cpp, dart, dotnet, elixir, firefox, go_build, go_mod,
        gradle, haskell, jetbrains, maven, node_modules, npm, nvm, pip, pnpm, poetry, pyenv,
        python_pycache, python_venv, python_venv_unmanaged, ruby, rustup, thumbnails, trash, uv,
        vscode, yarn, zen, zig, Signature, StalenessSignal, CACHEDIR_TAG_SIGNATURE, REGISTRY,
    };
    use crate::domain::{
        preselected, stale_worktree, Category, CleanMethod, OwnerKind, Pin, Plan, ProjectGroup,
        Safety, ScanReport, ScanResult, Settings, Staleness, ToolchainDefaults, Volume,
        VolumeMount, CCACHE_DIR, COMPOSER_CACHE, GEM_USER_DIR, GO_BUILD_CACHE, GO_MOD_CACHE,
        NUGET_PACKAGES, PNPM_STORE, PUB_CACHE, YARN_CACHE,
    };

    fn remove_tree(c: &Candidate<'_>) -> CleanMethod {
        CleanMethod::RemoveTree {
            path: c.dir.path.clone(),
        }
    }

    fn never(_: &Candidate<'_>) -> bool {
        false
    }

    /// `target/` beside `Cargo.toml`, stale by `Cargo.lock`'s mtime.
    const MARKER: Detector = Detector {
        id: "marker",
        label: "Marker",
        signature: Signature::MarkerBeside {
            dir_name: "target",
            marker: "Cargo.toml",
        },
        category: Category::BuildArtifacts,
        safety: Safety::Regenerates,
        staleness: StalenessSignal::EvidenceMtime { file: "Cargo.lock" },
        files_of_interest: &["Cargo.lock"],
        files_to_read: &[],
        recurrence_tip: None,
        clean: remove_tree,
        orphaned: never,
        note: None,
    };

    static MARKER_FIRST: &[Detector] = &[MARKER, cachedir_tag::DETECTOR];
    static MARKER_LAST: &[Detector] = &[cachedir_tag::DETECTOR, MARKER];
    static MARKER_ONLY: &[Detector] = &[MARKER];

    fn tag() -> String {
        format!("{CACHEDIR_TAG_SIGNATURE}\n# a cache\n")
    }

    fn scan(tree: &Tree, registry: &'static [Detector]) -> Vec<Item> {
        tree.scan(
            registry,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        )
    }

    /// [`scan`] of the whole registry on a host with `cargo`.
    fn scan_with_cargo(tree: &Tree) -> Vec<Item> {
        let host = host_running(&["cargo"]);
        tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host)
    }

    fn ids(items: &[Item]) -> Vec<&'static str> {
        items.iter().map(|item| item.detector).collect()
    }

    #[test]
    fn a_cachedir_tag_dir_is_one_item_sized_as_its_whole_subtree() {
        let tag = tag();
        let tree = Tree::new(HOME)
            .file("notes.txt", 50)
            .file_with("proj/cache/CACHEDIR.TAG", &tag)
            .file("proj/cache/a/blob", 100)
            .file("proj/cache/a/b/blob", 200)
            .dir("proj/cache/empty")
            .file_with("proj/cache/nested/CACHEDIR.TAG", &tag)
            .file("proj/cache/nested/blob", 300);
        let items = scan(&tree, REGISTRY);
        assert_eq!(items.len(), 1, "{items:?}");
        let item = &items[0];
        let path = PathBuf::from("/home/ana/proj/cache");
        assert_eq!(item.path, path);
        assert_eq!(item.size_bytes, 2 * tag.len() as u64 + 600);
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
    }

    #[test]
    fn a_marker_signature_beats_cachedir_tag_on_the_same_dir() {
        let tree = Tree::new(HOME)
            .file_with("proj/Cargo.toml", "[package]\n")
            .file("proj/Cargo.lock", 10)
            .mtime("proj/Cargo.lock", 1_700_000_000)
            .file_with("proj/target/CACHEDIR.TAG", &cargo_tag())
            .file("proj/target/debug/app", 1000);
        assert_eq!(ids(&scan(&tree, REGISTRY)), ["cargo-target"]);
        for registry in [MARKER_FIRST, MARKER_LAST] {
            let items = scan(&tree, registry);
            assert_eq!(ids(&items), ["marker"]);
            assert_eq!(items[0].path, PathBuf::from("/home/ana/proj/target"));
            assert_eq!(
                items[0].staleness,
                Staleness::EvidenceMtime {
                    file: "Cargo.lock".into(),
                    at: 1_700_000_000
                }
            );
        }
    }

    #[test]
    fn the_walk_does_not_cross_a_device_or_follow_a_symlink() {
        let tag = tag();
        let tree = Tree::new(HOME)
            .dir_on("mnt", 2)
            .file_with("mnt/CACHEDIR.TAG", &tag)
            .file("mnt/blob", 5000)
            .symlink("link", "mnt")
            .file_with("cache/CACHEDIR.TAG", &tag)
            .file("cache/blob", 100)
            .dir_on("cache/mnt", 3)
            .file_with("cache/mnt/sub/CACHEDIR.TAG", &tag)
            .file("cache/mnt/sub/blob", 7000)
            .symlink("cache/link", "mnt");
        let items = scan(&tree, REGISTRY);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].path, PathBuf::from("/home/ana/cache"));
        assert_eq!(items[0].size_bytes, tag.len() as u64 + 100);
    }

    #[test]
    fn a_marker_without_its_sibling_is_not_claimed() {
        let tree = Tree::new(HOME)
            .file_with("ws/Cargo.toml", "[workspace]\n")
            .file("ws/crate/target/debug/app", 1000)
            .file_with("ws/crate/target/Cargo.toml", "[package]\n")
            .file("bare/target/debug/app", 1000)
            .dir("dir-marker/Cargo.toml")
            .file("dir-marker/target/debug/app", 1000)
            .file_with("linked/real.toml", "[package]\n")
            .symlink("linked/Cargo.toml", "linked/real.toml")
            .file("linked/target/debug/app", 1000);
        assert_eq!(scan(&tree, MARKER_ONLY), []);

        let with_sibling = Tree::new(HOME)
            .file_with("proj/Cargo.toml", "[package]\n")
            .file("proj/target/debug/app", 1000);
        assert_eq!(ids(&scan(&with_sibling, MARKER_ONLY)), ["marker"]);
    }

    #[test]
    fn a_tag_at_the_tree_root_is_refused_and_the_walk_descends() {
        let tag = tag();
        let tree = Tree::new(HOME)
            .file_with("CACHEDIR.TAG", &tag)
            .file("notes.txt", 50)
            .file_with(".cache/thumbs/CACHEDIR.TAG", &tag)
            .file(".cache/thumbs/blob", 100);
        let items = scan(&tree, REGISTRY);
        assert_eq!(ids(&items), ["cachedir-tag"]);
        assert_eq!(items[0].path, PathBuf::from("/home/ana/.cache/thumbs"));
        assert_eq!(items[0].size_bytes, tag.len() as u64 + 100);
    }

    #[test]
    fn a_tag_at_a_repository_root_is_refused_and_the_walk_descends() {
        let tag = tag();
        let tree = Tree::new(HOME)
            .file("repo/.git/HEAD", 20)
            .file_with("repo/CACHEDIR.TAG", &tag)
            .file("repo/src/main.rs", 500)
            .file_with("repo/build/cache/CACHEDIR.TAG", &tag)
            .file("repo/build/cache/blob", 100);
        let items = scan(&tree, REGISTRY);
        assert_eq!(ids(&items), ["cachedir-tag"]);
        assert_eq!(items[0].path, PathBuf::from("/home/ana/repo/build/cache"));
    }

    #[test]
    fn a_tag_in_home_below_the_scan_root_is_refused() {
        let tag = tag();
        let tree = Tree::new("/home")
            .file_with("ana/CACHEDIR.TAG", &tag)
            .file("ana/notes.txt", 50)
            .file_with("ana/.cache/thumbs/CACHEDIR.TAG", &tag)
            .file("ana/.cache/thumbs/blob", 100);
        let items = scan(&tree, REGISTRY);
        assert_eq!(ids(&items), ["cachedir-tag"]);
        assert_eq!(items[0].path, PathBuf::from("/home/ana/.cache/thumbs"));
    }

    const PINNED_AT: i64 = 1_700_000_000;

    /// Whether the parent's evidence holds [`PINNED_AT`] as the directory's
    /// own mtime.
    fn dir_mtime_is_pinned(c: &Candidate<'_>) -> bool {
        let mtime = c
            .parent
            .zip(c.dir.name())
            .and_then(|(p, name)| p.dir_mtime(name));
        mtime == Some(PINNED_AT)
    }

    /// [`MARKER`], orphaned when its parent recorded [`PINNED_AT`] for it.
    static DIR_MTIME_PROBE: &[Detector] = &[Detector {
        id: "dir-mtime-probe",
        orphaned: dir_mtime_is_pinned,
        ..MARKER
    }];

    fn gitdir_missing(c: &Candidate<'_>) -> bool {
        c.project.gitdir_missing
    }

    /// [`MARKER`], orphaned when its project's gitdir is missing.
    static PROJECT_PROBE: &[Detector] = &[Detector {
        id: "project-probe",
        orphaned: gitdir_missing,
        ..MARKER
    }];

    fn orphaned_by_path(items: &[Item]) -> Vec<(String, bool)> {
        items
            .iter()
            .map(|item| (item.path.display().to_string(), item.orphaned))
            .collect()
    }

    #[test]
    fn the_evidence_holds_the_mtime_of_every_child_dir_but_no_symlink() {
        let tree = Tree::new(HOME)
            .dir("a")
            .mtime("a", 1)
            .dir("b")
            .file("f", 10)
            .mtime("f", 2)
            .symlink("link", "a");
        let walk = Walk {
            tree: &tree,
            registry: MARKER_ONLY,
            disabled: &[],
            projects: &[],
            no_project: ProjectContext::default(),
            home: Path::new(HOME),
            host: &HostContext::default(),
            to_read: BTreeSet::new(),
            of_interest: BTreeSet::new(),
            nested_of_interest: BTreeSet::new(),
        };
        let ev = walk.evidence(Path::new(""));
        assert_eq!(ev.dir_mtimes, BTreeMap::from([("a".to_string(), 1)]));
        assert_eq!(ev.mtimes, BTreeMap::new());
    }

    #[test]
    fn the_evidence_holds_the_mtime_of_each_listed_dir_inside_a_child_dir() {
        let tree = Tree::new(HOME)
            .dir("debug/deps")
            .mtime("debug/deps", 1)
            .dir("debug/build")
            .mtime("debug/build", 2)
            .dir("debug/incremental")
            .file("debug/.fingerprint", 10)
            .mtime("debug/.fingerprint", 3)
            .dir("release/deps/deep/deps")
            .mtime("release/deps", 4)
            .mtime("release/deps/deep/deps", 5)
            .dir_on("mnt/deps", 2)
            .mtime("mnt/deps", 6)
            .dir_on("away", 2)
            .dir("away/deps")
            .mtime("away/deps", 7)
            .symlink("link", "debug");
        let walk = Walk {
            tree: &tree,
            registry: MARKER_ONLY,
            disabled: &[],
            projects: &[],
            no_project: ProjectContext::default(),
            home: Path::new(HOME),
            host: &HostContext::default(),
            to_read: BTreeSet::new(),
            of_interest: BTreeSet::new(),
            nested_of_interest: BTreeSet::from(["deps", ".fingerprint", "incremental"]),
        };
        let ev = walk.evidence(Path::new(""));
        assert_eq!(
            ev.nested_dir_mtimes,
            BTreeMap::from([
                ("debug/deps".to_string(), 1),
                ("release/deps".to_string(), 4)
            ])
        );
    }

    #[test]
    fn a_dir_mtime_reaches_the_parent_evidence_during_a_scan() {
        let tree = Tree::new(HOME)
            .file_with("pinned/Cargo.toml", "[package]\n")
            .dir("pinned/target")
            .mtime("pinned/target", PINNED_AT)
            .file_with("unset/Cargo.toml", "[package]\n")
            .dir("unset/target");
        assert_eq!(
            orphaned_by_path(&scan(&tree, DIR_MTIME_PROBE)),
            [
                ("/home/ana/pinned/target".into(), true),
                ("/home/ana/unset/target".into(), false),
            ]
        );
    }

    #[test]
    fn the_nearest_declared_project_wins_for_its_subtree_only() {
        let missing = ProjectContext {
            gitdir_missing: true,
            ..ProjectContext::default()
        };
        let tree = Tree::new(HOME)
            .file_with("free/Cargo.toml", "[package]\n")
            .dir("free/target")
            .project("outer", missing.clone())
            .file_with("outer/Cargo.toml", "[package]\n")
            .dir("outer/target")
            .file_with("outer/deeper/Cargo.toml", "[package]\n")
            .dir("outer/deeper/target")
            .project("outer/inner", ProjectContext::default())
            .file_with("outer/inner/Cargo.toml", "[package]\n")
            .dir("outer/inner/target")
            .file_with("own/Cargo.toml", "[package]\n")
            .project("own/target", missing.clone());
        assert_eq!(
            orphaned_by_path(&scan(&tree, PROJECT_PROBE)),
            [
                ("/home/ana/free/target".into(), false),
                ("/home/ana/outer/deeper/target".into(), true),
                ("/home/ana/outer/inner/target".into(), false),
                ("/home/ana/outer/target".into(), true),
                ("/home/ana/own/target".into(), true),
            ]
        );
        let items = tree.scan(
            PROJECT_PROBE,
            &missing,
            Path::new(HOME),
            &HostContext::default(),
        );
        let free = items.iter().find(|i| i.path.ends_with("free/target"));
        assert!(free.expect("free/target is claimed").orphaned);
        let inner = items.iter().find(|i| i.path.ends_with("inner/target"));
        assert!(!inner.expect("inner/target is claimed").orphaned);
    }

    /// A home holding one directory for each System & apps detector, plus
    /// what lies beside them and must not be claimed.
    fn system_and_apps_home() -> Tree {
        Tree::new(HOME)
            .file(".cache/thumbnails/normal/a.png", 100)
            .file(".local/share/Trash/files/old.txt", 200)
            .file(".local/share/Trash/info/old.txt.trashinfo", 50)
            .file(".cache/JetBrains/IntelliJIdea2025.2/caches/index", 300)
            .file(".config/Code/Cache/data_0", 400)
            .file(".config/Code/CachedData/abc/blob", 500)
            .file_with(".config/Code/User/settings.json", "{}")
            .file(
                ".cache/mozilla/firefox/abc.default-release/cache2/entries/x",
                600,
            )
            .file(
                ".cache/mozilla/firefox/abc.default-release/startupCache/y",
                70,
            )
            .file(".cache/zen/abc.Default (release)/cache2/entries/z", 650)
            .file(".cache/zen/abc.Default (release)/startupCache/w", 60)
            .file(".cache/chromium/Default/Cache/data_1", 700)
            .file_with(".mozilla/firefox/abc.default-release/places.sqlite", "db")
    }

    fn by_path(items: &[Item]) -> Vec<(String, &'static str)> {
        items
            .iter()
            .map(|item| (item.path.display().to_string(), item.detector))
            .collect()
    }

    #[test]
    fn each_system_and_apps_detector_claims_its_own_dir_and_nothing_else() {
        let items = scan(&system_and_apps_home(), REGISTRY);
        assert_eq!(
            by_path(&items),
            [
                (
                    "/home/ana/.cache/JetBrains/IntelliJIdea2025.2".into(),
                    "jetbrains"
                ),
                ("/home/ana/.cache/chromium/Default/Cache".into(), "chromium"),
                (
                    "/home/ana/.cache/mozilla/firefox/abc.default-release/cache2".into(),
                    "firefox"
                ),
                ("/home/ana/.cache/thumbnails".into(), "thumbnails"),
                (
                    "/home/ana/.cache/zen/abc.Default (release)/cache2".into(),
                    "zen"
                ),
                ("/home/ana/.config/Code/Cache".into(), "vscode"),
                ("/home/ana/.config/Code/CachedData".into(), "vscode"),
                ("/home/ana/.local/share/Trash".into(), "trash"),
            ]
        );
        for item in &items {
            assert_eq!(
                item.category,
                Category::SystemApps,
                "{}",
                item.path.display()
            );
            let browser = [
                firefox::DETECTOR.id,
                zen::DETECTOR.id,
                chromium::DETECTOR.id,
            ]
            .contains(&item.detector);
            assert_eq!(item.note.is_some(), browser, "{}", item.path.display());
        }
        let size = |id: &str| items.iter().find(|i| i.detector == id).unwrap().size_bytes;
        assert_eq!(size(thumbnails::DETECTOR.id), 100);
        assert_eq!(size(trash::DETECTOR.id), 250);
        assert_eq!(size(firefox::DETECTOR.id), 600);
        assert_eq!(size(zen::DETECTOR.id), 650);
    }

    #[test]
    fn each_jetbrains_product_is_its_own_item() {
        let tree = Tree::new(HOME)
            .file(".cache/JetBrains/IntelliJIdea2025.2/caches/index", 300)
            .file(".cache/JetBrains/PyCharm2024.3/caches/index", 400)
            .file(".cache/JetBrains/loose.log", 9);
        let items = scan(&tree, REGISTRY);
        assert_eq!(
            by_path(&items),
            [
                (
                    "/home/ana/.cache/JetBrains/IntelliJIdea2025.2".into(),
                    jetbrains::DETECTOR.id
                ),
                (
                    "/home/ana/.cache/JetBrains/PyCharm2024.3".into(),
                    jetbrains::DETECTOR.id
                ),
            ]
        );
    }

    #[test]
    fn vscode_settings_beside_its_caches_are_not_claimed() {
        let tree = Tree::new(HOME)
            .file(".config/VSCodium/CachedExtensionVSIXs/ext.vsix", 10)
            .file_with(".config/VSCodium/User/settings.json", "{}")
            .file_with(".config/Code/User/settings.json", "{}");
        assert_eq!(
            by_path(&scan(&tree, REGISTRY)),
            [(
                "/home/ana/.config/VSCodium/CachedExtensionVSIXs".into(),
                vscode::DETECTOR.id
            )]
        );
    }

    #[test]
    fn the_trash_is_amber_and_empties_by_what_the_host_has() {
        let tree = system_and_apps_home();
        let trash_of = |host: &HostContext| {
            tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), host)
                .into_iter()
                .find(|item| item.detector == trash::DETECTOR.id)
                .expect("the Trash is claimed")
        };
        let without = trash_of(&HostContext::default());
        assert_eq!(without.safety, Safety::YourCall);
        assert!(!preselected(&without, 1_800_000_000, &Settings::default()));
        assert_eq!(
            without.clean.display(),
            "find /home/ana/.local/share/Trash/files /home/ana/.local/share/Trash/info \
             -xdev -mindepth 1 -delete"
        );
        let gio = HostContext {
            commands: BTreeSet::from(["gio".to_string()]),
            ..HostContext::default()
        };
        assert_eq!(trash_of(&gio).clean.display(), "gio trash --empty");
    }

    const NOW: i64 = 1_800_000_000;

    /// The `CACHEDIR.TAG` cargo writes in every target dir.
    fn cargo_tag() -> String {
        format!(
            "{CACHEDIR_TAG_SIGNATURE}\n\
             # This file is a cache directory tag created by cargo.\n\
             # For information about cache directory tags see https://bford.info/cachedir/\n"
        )
    }

    /// The Item at `path`, which the scan must have claimed.
    fn item_of<'a>(items: &'a [Item], path: &str) -> &'a Item {
        items
            .iter()
            .find(|item| item.path == Path::new(path))
            .unwrap_or_else(|| panic!("{path} is claimed: {items:?}"))
    }

    #[test]
    fn an_orphan_target_is_removed_by_rm_but_the_configured_target_dir_is_not_orphan() {
        let tag = cargo_tag();
        let tree = Tree::new(HOME)
            .file_with("old/target/CACHEDIR.TAG", &tag)
            .file("old/target/debug/app", 1000)
            .file_with("shared/target/CACHEDIR.TAG", &tag)
            .file("shared/target/debug/app", 2000);
        let configured = HostContext {
            cargo_target_dirs: crate::adapters::cargo_config::target_dir(
                "[build]\ntarget-dir = \"/home/ana/shared/target\"\n",
                Path::new("/home/ana"),
            )
            .into_iter()
            .collect(),
            ..HostContext::default()
        };
        let scan_on = |host| tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), host);

        let items = scan_on(&configured);
        let old = item_of(&items, "/home/ana/old/target");
        assert_eq!(old.detector, cargo_target::DETECTOR.id);
        assert!(old.orphaned);
        assert_eq!(
            old.clean.display(),
            "rm -rf --one-file-system -- /home/ana/old/target"
        );
        assert!(preselected(old, NOW, &Settings::default()));
        let shared = item_of(&items, "/home/ana/shared/target");
        assert_eq!(shared.detector, cargo_shared_target::DETECTOR.id);
        assert!(!shared.orphaned);
        assert_eq!(
            shared.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/ana/shared/target")
            }
        );

        let items = scan_on(&HostContext::default());
        let shared = item_of(&items, "/home/ana/shared/target");
        assert_eq!(shared.detector, cargo_target::DETECTOR.id);
        assert!(shared.orphaned);
    }

    #[test]
    fn a_cargo_tag_alone_never_makes_an_orphan_target() {
        let cargo = cargo_tag();
        let claimed_by_cargo_target = |tree: Tree, path: &str| {
            scan(&tree, REGISTRY).iter().any(|item| {
                item.detector == cargo_target::DETECTOR.id && item.path == Path::new(path)
            })
        };

        let docs = Tree::new(HOME)
            .file_with("proj/docs/CACHEDIR.TAG", &cargo)
            .file("proj/docs/index.html", 100);
        assert!(!claimed_by_cargo_target(docs, "/home/ana/proj/docs"));

        let repo = Tree::new(HOME)
            .file("target/.git/HEAD", 20)
            .file_with("target/CACHEDIR.TAG", &cargo)
            .file("target/debug/app", 1000);
        assert!(!claimed_by_cargo_target(repo, "/home/ana/target"));

        let other_tag = Tree::new(HOME)
            .file_with("proj/target/CACHEDIR.TAG", &tag())
            .file("proj/target/debug/app", 1000);
        assert!(!claimed_by_cargo_target(other_tag, "/home/ana/proj/target"));

        let repo_beside_a_manifest = Tree::new(HOME)
            .file_with("proj/Cargo.toml", "[package]\n")
            .file("proj/target/.git/HEAD", 20)
            .file_with("proj/target/CACHEDIR.TAG", &cargo)
            .file("proj/target/debug/app", 1000);
        assert!(!claimed_by_cargo_target(
            repo_beside_a_manifest,
            "/home/ana/proj/target"
        ));

        let repo_root = ProjectContext {
            repo_root: Some(Path::new(HOME).join("proj/target")),
            ..ProjectContext::default()
        };
        let repo_root_beside_a_manifest = Tree::new(HOME)
            .file_with("proj/Cargo.toml", "[package]\n")
            .project("proj/target", repo_root)
            .file_with("proj/target/CACHEDIR.TAG", &cargo)
            .file("proj/target/debug/app", 1000);
        assert!(!claimed_by_cargo_target(
            repo_root_beside_a_manifest,
            "/home/ana/proj/target"
        ));
    }

    fn scan_disabling(tree: &Tree, ids: &[&str]) -> Vec<(String, &'static str)> {
        let disabled: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
        let items = tree.scan_enabled(
            REGISTRY,
            &disabled,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        by_path(&items)
    }

    /// A cargo target holding cargo's tag, and a `node_modules` holding a
    /// tagged `.cache` beside an untagged package.
    fn disabled_tree() -> Tree {
        Tree::new(HOME)
            .file_with("proj/Cargo.toml", "[package]\n")
            .file_with("proj/target/CACHEDIR.TAG", &cargo_tag())
            .file("proj/target/debug/app", 1000)
            .file_with("web/package.json", "{}")
            .file("web/node_modules/a/index.js", 100)
            .file_with("web/node_modules/.cache/CACHEDIR.TAG", &tag())
            .file("web/node_modules/.cache/blob", 50)
    }

    #[test]
    fn a_disabled_detectors_dir_is_descended_and_claimed_only_by_an_enabled_one() {
        let tree = disabled_tree();
        assert_eq!(
            scan_disabling(&tree, &[]),
            [
                ("/home/ana/proj/target".into(), "cargo-target"),
                ("/home/ana/web/node_modules".into(), "node-modules"),
            ]
        );
        assert_eq!(
            scan_disabling(&tree, &["node-modules"]),
            [
                ("/home/ana/proj/target".into(), "cargo-target"),
                ("/home/ana/web/node_modules/.cache".into(), "cachedir-tag"),
            ]
        );
        assert_eq!(
            scan_disabling(&tree, &["cargo-target"]),
            [
                ("/home/ana/proj/target".into(), "cachedir-tag"),
                ("/home/ana/web/node_modules".into(), "node-modules"),
            ]
        );
        let none = scan_disabling(&tree, &["cargo-target", "node-modules", "cachedir-tag"]);
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn disabling_every_detector_claims_nothing() {
        let tree = system_and_apps_home()
            .file_with("proj/Cargo.toml", "[package]\n")
            .file_with("proj/target/CACHEDIR.TAG", &cargo_tag());
        assert!(!scan_disabling(&tree, &[]).is_empty());
        let every = crate::detectors::detector_ids();
        let none = scan_disabling(&tree, &every);
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn a_tagless_target_beside_a_manifest_is_not_claimed() {
        let tree = Tree::new(HOME)
            .file_with("proj/Cargo.toml", "[package]\n")
            .file("proj/target/debug/app", 1000);
        let items = scan(&tree, REGISTRY);
        let target = Path::new("/home/ana/proj/target");
        assert!(!items.iter().any(|item| item.path == target), "{items:?}");
    }

    /// The repo every checkout in [`checkouts_tree`] but `solo` belongs to.
    const LETEO: &str = "/home/ana/Projects/leteo";

    /// The project of the checkout at `rel`, a linked worktree of
    /// `worktree_of` if given, under an agent checkout root as the default
    /// [`Settings`] say.
    fn checkout(rel: &str, worktree_of: Option<&str>) -> ProjectContext {
        let root = Path::new(HOME).join(rel);
        ProjectContext {
            under_agent_checkout: Settings::default().is_agent_checkout(&root, Path::new(HOME)),
            repo_root: Some(root),
            worktree_of: worktree_of.map(PathBuf::from),
            ..ProjectContext::default()
        }
    }

    /// A home holding the repo `leteo`, two worktrees of it, an agent
    /// checkout that is also a worktree of it, and the lone repo `solo`; each
    /// a Rust project with a `target/` cargo built and tagged.
    fn checkouts_tree() -> Tree {
        let tag = cargo_tag();
        let checkouts = [
            ("Projects/leteo", None),
            ("Projects/leteo-wt-a", Some(LETEO)),
            ("Projects/leteo-wt-b", Some(LETEO)),
            ("Projects/Agentic/projects/p1/repos/leteo_wt_x", Some(LETEO)),
            ("Projects/solo", None),
        ];
        checkouts
            .into_iter()
            .fold(Tree::new(HOME), |tree, (rel, worktree_of)| {
                tree.project(rel, checkout(rel, worktree_of))
                    .file_with(&format!("{rel}/Cargo.toml"), "[package]\n")
                    .file_with(&format!("{rel}/target/CACHEDIR.TAG"), &tag)
                    .file(&format!("{rel}/target/debug/app"), 1000)
            })
    }

    #[test]
    fn a_repo_its_worktrees_and_an_agent_checkout_group_under_one_repo() {
        let mut items = scan(&checkouts_tree(), REGISTRY);
        cargo_target::scope_recurrence_tip(&mut items);
        let targets: Vec<&Item> = items
            .iter()
            .filter(|item| item.detector == cargo_target::DETECTOR.id)
            .collect();
        assert_eq!(targets.len(), 5, "{items:?}");

        let owner = |item: &Item| {
            item.owner
                .clone()
                .expect("a checkout's target has an owner")
        };
        let leteo: Vec<&Item> = targets
            .iter()
            .copied()
            .filter(|item| owner(item).group.as_deref() == Some(Path::new(LETEO)))
            .collect();
        assert_eq!(leteo.len(), 4, "{leteo:?}");
        let count = |kind| leteo.iter().filter(|item| owner(item).kind == kind).count();
        assert_eq!(
            [
                count(OwnerKind::Repo),
                count(OwnerKind::Worktree),
                count(OwnerKind::AgentCheckout),
            ],
            [1, 2, 1]
        );
        assert!(leteo.iter().all(|item| item.recurrence_tip.is_some()));

        let solo = item_of(&items, "/home/ana/Projects/solo/target");
        assert_eq!(solo.detector, cargo_target::DETECTOR.id);
        assert_eq!(owner(solo).kind, OwnerKind::Repo);
        assert_eq!(solo.recurrence_tip, None);
    }

    /// The project of everything below the makepkg dir `rel`, which holds a
    /// `PKGBUILD`.
    fn pkgbuild(rel: &str) -> ProjectContext {
        ProjectContext {
            pkgbuild_dir: Some(Path::new(HOME).join(rel)),
            ..ProjectContext::default()
        }
    }

    /// The makepkg dir `aur/foo`, with a Rust project unpacked and built in
    /// its `src/`.
    fn makepkg_src_tree() -> Tree {
        Tree::new(HOME)
            .project("aur/foo", pkgbuild("aur/foo"))
            .file_with("aur/foo/PKGBUILD", "pkgname=foo\n")
            .file_with("aur/foo/src/foo/Cargo.toml", "[package]\n")
            .file_with("aur/foo/src/foo/target/CACHEDIR.TAG", &cargo_tag())
            .file("aur/foo/src/foo/target/release/foo", 1000)
    }

    /// The makepkg dir `aur/bar`, a Rust project itself, built beside its
    /// `PKGBUILD` and not in `src/`.
    fn makepkg_beside_tree() -> Tree {
        Tree::new(HOME)
            .project("aur/bar", pkgbuild("aur/bar"))
            .file_with("aur/bar/PKGBUILD", "pkgname=bar\n")
            .file_with("aur/bar/Cargo.toml", "[package]\n")
            .file_with("aur/bar/target/CACHEDIR.TAG", &cargo_tag())
            .file("aur/bar/target/release/bar", 1000)
    }

    #[test]
    fn a_target_inside_a_makepkg_src_dir_is_a_build_leftover() {
        let items = scan(&makepkg_src_tree(), REGISTRY);
        let foo = item_of(&items, "/home/ana/aur/foo/src/foo/target");
        assert_eq!(foo.detector, cargo_target::DETECTOR.id);
        let owner = foo.owner.as_ref().expect("a makepkg target has an owner");
        assert_eq!(owner.kind, OwnerKind::BuildLeftover);
        assert_eq!(owner.group.as_deref(), Some(Path::new("/home/ana/aur/foo")));

        let items = scan(&makepkg_beside_tree(), REGISTRY);
        let bar = item_of(&items, "/home/ana/aur/bar/target");
        assert_eq!(bar.detector, cargo_target::DETECTOR.id);
        let kind = bar.owner.as_ref().map(|owner| owner.kind);
        assert_ne!(kind, Some(OwnerKind::BuildLeftover));
    }

    /// Every non-orphan `cargo-target` command pins its manifest, its target
    /// dir and cargo's build dir to the shown path, so nothing else is
    /// removed (D93).
    #[test]
    fn every_non_orphan_target_command_pins_its_manifest_target_and_build_dir() {
        let trees = [checkouts_tree(), makepkg_src_tree(), makepkg_beside_tree()];
        let mut checked = 0;
        for item in trees.iter().flat_map(scan_with_cargo) {
            if item.detector != cargo_target::DETECTOR.id || item.orphaned {
                continue;
            }
            let CleanMethod::ToolCommand { argv } = &item.clean else {
                panic!("{} is cleaned by {:?}", item.path.display(), item.clean);
            };
            let after = |flag: &str| {
                let at = argv.iter().position(|arg| arg == flag);
                at.and_then(|i| argv.get(i + 1)).map(String::as_str)
            };
            let manifest = item.path.parent().unwrap().join("Cargo.toml");
            assert_eq!(after("--manifest-path"), manifest.to_str(), "{argv:?}");
            assert_eq!(after("--target-dir"), item.path.to_str(), "{argv:?}");
            let build_dir = format!("build.build-dir=\"{}\"", item.path.display());
            assert_eq!(
                after("--config").map(String::from),
                Some(build_dir),
                "{argv:?}"
            );
            checked += 1;
        }
        assert!(checked >= 5, "only {checked} non-orphan targets checked");
    }

    /// The Plan accepts the command every `cargo-target` Item carries, orphan
    /// or not, with cargo on the host or without it, so what the detector shows can be run (D194).
    #[test]
    fn every_target_item_is_plannable() {
        let trees = [checkouts_tree(), makepkg_src_tree(), makepkg_beside_tree()];
        let mut checked = 0;
        let scans = trees
            .iter()
            .flat_map(|tree| [scan(tree, REGISTRY), scan_with_cargo(tree)]);
        for found in scans {
            let items: Vec<Item> = found
                .into_iter()
                .filter(|item| item.detector == cargo_target::DETECTOR.id)
                .collect();
            let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
            for (id, item) in scan.items() {
                assert!(
                    Plan::from_selection(&scan, &[id], &[]).is_ok(),
                    "{}: {:?}",
                    item.path.display(),
                    Plan::from_selection(&scan, &[id], &[]).err()
                );
                checked += 1;
            }
        }
        assert!(checked >= 5, "only {checked} targets checked");
    }

    const DAY: i64 = 86_400;

    #[test]
    fn a_worktree_with_a_missing_gitdir_is_stale_and_a_recently_used_one_is_not() {
        let gone = ProjectContext {
            repo_root: Some(Path::new(HOME).join("wt-gone")),
            gitdir_missing: true,
            ..ProjectContext::default()
        };
        let fresh = ProjectContext {
            repo_root: Some(Path::new(HOME).join("wt-fresh")),
            worktree_of: Some(Path::new(HOME).join("repo")),
            last_commit_at: Some(NOW - 3 * DAY),
            ..ProjectContext::default()
        };
        let tag = cargo_tag();
        let tree = Tree::new(HOME)
            .project("wt-gone", gone)
            .file_with("wt-gone/Cargo.toml", "[package]\n")
            .file_with("wt-gone/target/CACHEDIR.TAG", &tag)
            .file("wt-gone/target/debug/app", 1000)
            .project("wt-fresh", fresh)
            .file_with("wt-fresh/Cargo.toml", "[package]\n")
            .file_with("wt-fresh/target/CACHEDIR.TAG", &tag)
            .file("wt-fresh/target/debug/app", 1000)
            .file("wt-fresh/target/.rustc_info.json", 100)
            .mtime("wt-fresh/target/debug", NOW - DAY)
            .mtime("wt-fresh/target/.rustc_info.json", NOW - DAY);
        let items = scan(&tree, REGISTRY);
        let settings = Settings::default();

        let gone = item_of(&items, "/home/ana/wt-gone/target");
        assert_eq!(gone.detector, cargo_target::DETECTOR.id);
        assert!(stale_worktree(gone, NOW, &settings));

        let fresh = item_of(&items, "/home/ana/wt-fresh/target");
        assert_eq!(fresh.detector, cargo_target::DETECTOR.id);
        assert!(!stale_worktree(fresh, NOW, &settings));
        assert!(
            matches!(fresh.staleness, Staleness::EvidenceMtime { at, .. } if at == NOW - DAY),
            "{:?}",
            fresh.staleness
        );
    }

    #[test]
    fn a_target_used_only_by_cargo_check_is_not_stale() {
        let tree = Tree::new(HOME)
            .file_with("proj/Cargo.toml", "[package]\n")
            .file_with("proj/target/CACHEDIR.TAG", &cargo_tag())
            .file("proj/target/.rustc_info.json", 100)
            .mtime("proj/target/.rustc_info.json", NOW - 30 * DAY)
            .file("proj/target/debug/deps/libproj.rmeta", 1000)
            .mtime("proj/target/debug", NOW - 30 * DAY)
            .mtime("proj/target/debug/deps", NOW - DAY);
        let items = scan(&tree, REGISTRY);

        let target = item_of(&items, "/home/ana/proj/target");
        assert_eq!(target.detector, cargo_target::DETECTOR.id);
        assert_eq!(
            target.staleness,
            Staleness::EvidenceMtime {
                file: "debug/deps".into(),
                at: NOW - DAY,
            }
        );
        assert!(!preselected(target, NOW, &Settings::default()));
    }

    #[test]
    fn rust_toolchains_are_amber_and_cargo_caches_are_claimed_whole() {
        let toolchains = [
            "stable-x86_64-unknown-linux-gnu",
            "1.97.0-x86_64-unknown-linux-gnu",
        ];
        let tree = toolchains
            .iter()
            .fold(Tree::new(HOME), |tree, name| {
                let rel = format!(".rustup/toolchains/{name}");
                tree.file(&format!("{rel}/bin/rustc"), 1000)
                    .file(&format!("{rel}/lib/librustc_driver.so"), 2000)
            })
            .symlink(
                ".rustup/toolchains/stable",
                ".rustup/toolchains/stable-x86_64-unknown-linux-gnu",
            )
            .file_with(".cargo/registry/CACHEDIR.TAG", &cargo_tag())
            .file(".cargo/registry/cache/index.crates.io/serde.crate", 100)
            .file(".cargo/registry/index/index.crates.io/config.json", 10)
            .file(".cargo/registry/src/index.crates.io/serde/lib.rs", 50)
            .file(".cargo/git/db/dep/HEAD", 20)
            .file(".cargo/git/checkouts/dep/abc/lib.rs", 30);
        let items = scan(&tree, REGISTRY);
        let settings = Settings::default();

        for name in toolchains {
            let path = format!("/home/ana/.rustup/toolchains/{name}");
            let toolchain = item_of(&items, &path);
            assert_eq!(toolchain.detector, rustup::DETECTOR.id);
            assert_eq!(toolchain.category, Category::PackageCaches);
            assert_eq!(toolchain.safety, Safety::YourCall);
            assert_eq!(toolchain.size_bytes, 3000);
            assert!(!preselected(toolchain, NOW, &settings));
            let orphaned = Item {
                orphaned: true,
                ..toolchain.clone()
            };
            assert!(!preselected(&orphaned, NOW, &settings));
            assert_eq!(
                toolchain.clean.display(),
                format!("rm -rf --one-file-system -- {path}")
            );
        }
        let toolchain_items = items
            .iter()
            .filter(|item| item.detector == rustup::DETECTOR.id)
            .count();
        assert_eq!(toolchain_items, toolchains.len(), "{items:?}");
        let link = Path::new("/home/ana/.rustup/toolchains/stable");
        assert!(
            !items.iter().any(|item| item.path.starts_with(link)),
            "{items:?}"
        );

        let registry = item_of(&items, "/home/ana/.cargo/registry");
        assert_eq!(registry.detector, cargo_registry::DETECTOR.id);
        assert_eq!(
            registry.clean.display(),
            "rm -rf --one-file-system -- /home/ana/.cargo/registry/cache \
             /home/ana/.cargo/registry/index /home/ana/.cargo/registry/src"
        );
        let git = item_of(&items, "/home/ana/.cargo/git");
        assert_eq!(git.detector, cargo_git::DETECTOR.id);
        assert_eq!(
            git.clean.display(),
            "rm -rf --one-file-system -- /home/ana/.cargo/git/checkouts /home/ana/.cargo/git/db"
        );
        for cache in [registry, git] {
            assert_eq!(cache.category, Category::PackageCaches);
            assert_eq!(cache.safety, Safety::Regenerates);
        }
    }

    /// Stands in for a package-cache detector that claims `~/.cache/<name>`.
    const fn stub(id: &'static str, path: &'static str) -> Detector {
        Detector {
            id,
            label: "Stub",
            signature: Signature::KnownPath { path },
            category: Category::PackageCaches,
            ..MARKER
        }
    }

    static WITH_STUBS: &[Detector] = &[
        thumbnails::DETECTOR,
        trash::DETECTOR,
        jetbrains::DETECTOR,
        vscode::DETECTOR,
        firefox::DETECTOR,
        chromium::DETECTOR,
        cachedir_tag::DETECTOR,
        stub("uv", "~/.cache/uv"),
        stub("pip", "~/.cache/pip"),
    ];

    #[test]
    fn the_remainder_covers_only_what_no_detector_claimed() {
        let tree = Tree::new(HOME)
            .file(".cache/uv/archive-v0/blob", 900)
            .file(".cache/pip/http/blob", 800)
            .file(".cache/foo/blob", 80 * 1024 * 1024)
            .file(".cache/small-a/blob", 10)
            .file(".cache/small-b/x/blob", 20)
            .file(".cache/mozilla/firefox/abc.default/cache2/x", 600)
            .file(".cache/loose-file", 5)
            .dir_on(".cache/mounted", 2)
            .file(".cache/mounted/blob", 7000)
            .symlink(".cache/linked", ".cache/foo");
        let home = Path::new(HOME);
        let claimed = scan(&tree, WITH_STUBS);
        assert_eq!(ids(&claimed), ["firefox", "pip", "uv"]);

        let items = remainder(home, &tree.cache_entries(".cache"), &claimed);
        assert!(items.iter().all(|i| i.detector == cache_remainder::ID));
        assert_eq!(items.len(), 2, "{items:?}");

        let foo = &items[0];
        assert_eq!(foo.path, PathBuf::from("/home/ana/.cache/foo"));
        assert_eq!(foo.size_bytes, 80 * 1024 * 1024);
        assert!(foo.size_bytes > THRESHOLD_BYTES);
        assert_eq!(foo.safety, Safety::YourCall);

        let rest = &items[1];
        assert_eq!(rest.path, PathBuf::from("/home/ana/.cache"));
        assert_eq!(rest.size_bytes, 30);
        assert_eq!(
            rest.clean.display(),
            "rm -rf --one-file-system -- /home/ana/.cache/small-a /home/ana/.cache/small-b"
        );
        for item in &items {
            let shown = format!("{} {}", item.path.display(), item.clean.display());
            for name in ["uv", "pip", "mozilla", "mounted", "linked", "loose"] {
                assert!(!shown.contains(name), "{name} in {shown}");
            }
        }
    }

    fn version(tool: &str, version: &str) -> Pin {
        Pin::Version {
            tool: tool.to_owned(),
            version: version.to_owned(),
        }
    }

    #[test]
    fn the_pin_index_holds_every_offered_dir_and_nothing_the_walk_skips() {
        let tree = Tree::new(HOME)
            .file_with("a/.tool-versions", "nodejs 20.11.0 # lts\npython 3.12.1\n")
            .file_with("a/.nvmrc", "20.11.0\n")
            .file_with(
                "b/mise.toml",
                "[tools]\nnode = [\"20.11.0\", \"18.19.0\"]\n",
            )
            .file_with(
                "b/rust-toolchain.toml",
                "[toolchain]\nchannel = \"1.82.0\"\n",
            )
            .file_with("c/.python-version", "3.12.1\n")
            .file_with("c/.sdkmanrc", "java=21.0.2-tem\n")
            .symlink("d/.tool-versions", "a/.tool-versions")
            .file_with("e/Cargo.toml", "[package]\n")
            .file_with("e/target/CACHEDIR.TAG", &cargo_tag())
            .file_with("e/target/debug/.nvmrc", "22.0.0\n")
            .dir_on("f", 2)
            .file_with("f/.nvmrc", "16.20.2\n");
        let claimed = scan(&tree, REGISTRY);
        assert_eq!(
            by_path(&claimed),
            [("/home/ana/e/target".into(), cargo_target::DETECTOR.id)]
        );

        let mut want = PinIndex::default();
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|rel| Path::new(HOME).join(rel));
        want.insert(
            &a,
            [
                version("node", "20.11.0"),
                version("python", "3.12.1"),
                version("node", "20.11.0"),
            ],
        );
        want.insert(
            &b,
            [
                version("node", "20.11.0"),
                version("node", "18.19.0"),
                version("rust", "1.82.0"),
            ],
        );
        want.insert(
            &c,
            [version("python", "3.12.1"), version("java", "21.0.2-tem")],
        );
        want.insert(&d, [Pin::Unknown { tool: None }]);
        let pins = tree.pins(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        assert_eq!(pins, want);

        let shared = &pins.pinned()["node"]["20.11.0"];
        assert_eq!(
            shared,
            &BTreeSet::from(["/home/ana/a".to_string(), "/home/ana/b".to_string()])
        );
        assert_eq!(
            pins.unknown_any_tool(),
            &BTreeSet::from(["/home/ana/d".to_string()])
        );
        assert!(
            !pins.pinned()["node"].contains_key("22.0.0"),
            "under a claim"
        );
        assert!(
            !pins.pinned()["node"].contains_key("16.20.2"),
            "on another device"
        );
    }

    /// Every directory path the index names, whatever it says of it.
    fn indexed_paths(pins: &PinIndex) -> BTreeSet<&str> {
        let pinned = pins.pinned().values().flat_map(|v| v.values()).flatten();
        let unknown = pins.unknown().values().flatten();
        pinned
            .chain(unknown)
            .chain(pins.unknown_any_tool())
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn the_pin_index_skips_pins_in_third_party_trees_and_claimed_dirs() {
        let tree = Tree::new(HOME)
            .file_with("proj/.nvmrc", "20.11.0\n")
            .file_with("proj/node_modules/dep/.nvmrc", "16\n")
            .file_with("other/.tool-versions", "nodejs 21.0.0\n")
            .symlink(
                "proj/node_modules/dep2/.tool-versions",
                "other/.tool-versions",
            )
            .file_with("proj/.venv/lib/site-packages/pkg/.python-version", "3.8\n")
            .file_with("proj/.git/modules/sub/.nvmrc", "16\n")
            .file_with(".nvm/versions/node/v18/.nvmrc", "18\n")
            .file_with(".nvm/versions-old/.nvmrc", "14\n")
            .file_with("e/cache/CACHEDIR.TAG", &tag())
            .file_with("e/cache/.nvmrc", "22.0.0\n");
        let claimed = scan(&tree, REGISTRY);
        // `.nvm/versions/node/v18` is an installed Node version, which
        // `nvm-node` claims; its `.nvmrc` stays out of the index either way.
        assert_eq!(
            by_path(&claimed),
            [
                ("/home/ana/.nvm/versions/node/v18".into(), nvm::DETECTOR.id),
                ("/home/ana/e/cache".into(), "cachedir-tag"),
                (
                    "/home/ana/proj/node_modules".into(),
                    node_modules::DETECTOR.id
                ),
            ]
        );

        let pins = tree.pins(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );

        assert_eq!(
            indexed_paths(&pins),
            BTreeSet::from([
                "/home/ana/.nvm/versions-old",
                "/home/ana/other",
                "/home/ana/proj",
            ])
        );
        assert_eq!(
            pins.pinned()["node"]["20.11.0"],
            BTreeSet::from(["/home/ana/proj".to_string()])
        );
        assert!(pins.unknown_any_tool().is_empty(), "the symlink in dep2");
        for version in ["16", "18", "22.0.0"] {
            assert!(!pins.pinned()["node"].contains_key(version), "{version}");
        }
        assert!(!pins.pinned().contains_key("python"));
    }

    /// The report of a Scan of `tree` over [`REGISTRY`], with the pins its
    /// walk indexed and the given defaults, as the scan engine assembles it.
    fn report_of(tree: &Tree, defaults: ToolchainDefaults) -> ScanReport {
        let (project, home, host) = (
            ProjectContext::default(),
            Path::new(HOME),
            HostContext::default(),
        );
        let mut found: BTreeMap<&'static str, Findings> = BTreeMap::new();
        for item in tree.scan(REGISTRY, &project, home, &host) {
            found
                .entry(item.detector)
                .or_default()
                .items
                .push((item, true));
        }
        let volume = Volume {
            uuid: "u".into(),
            fs_type: "ext4".into(),
            encrypted: false,
            size_bytes: 1000,
            used_bytes: 500,
            avail_bytes: 500,
            mounts: vec![VolumeMount {
                target: "/".into(),
                fsroot: "/".into(),
                subvolume: None,
                options: vec!["rw".into()],
            }],
            contains_home: true,
        };
        report(ReportInput {
            volume,
            registry: REGISTRY,
            found,
            cache_items: Vec::new(),
            vm_image_items: Vec::new(),
            large_file_items: Vec::new(),
            libvirt_session: Findings::default(),
            libvirt_system: Findings::default(),
            agent_worktrees: Vec::new(),
            denied: Vec::new(),
            counted_bytes: 0,
            duration_ms: 0,
            now: 0,
            settings: &Settings::default(),
            pins: tree.pins(REGISTRY, &project, home, &host),
            toolchain_defaults: defaults,
            home,
        })
    }

    /// Each toolchain Item in `report`, as its path and its `unpinned` flag.
    fn toolchain_flags(report: &ScanReport) -> Vec<(String, bool)> {
        report
            .categories
            .iter()
            .flat_map(|c| &c.items)
            .filter_map(|i| {
                let t = i.item.toolchain.as_ref()?;
                Some((i.item.path.display().to_string(), t.unpinned))
            })
            .collect()
    }

    /// Node 16 and 20 installed by nvm, and a project pinning `20`.
    fn node_16_and_20_tree() -> Tree {
        Tree::new(HOME)
            .file(".nvm/versions/node/v16.20.2/bin/node", 10)
            .file(".nvm/versions/node/v20.11.0/bin/node", 10)
            .file_with("code/app/.nvmrc", "20\n")
    }

    fn nvm_default_18() -> ToolchainDefaults {
        ToolchainDefaults {
            nvm: Some(vec![version("node", "18")]),
            ..ToolchainDefaults::default()
        }
    }

    #[test]
    fn only_node_16_is_flagged_when_20_is_pinned_and_18_is_the_default() {
        let report = report_of(&node_16_and_20_tree(), nvm_default_18());
        assert_eq!(
            toolchain_flags(&report),
            [
                ("/home/ana/.nvm/versions/node/v16.20.2".into(), true),
                ("/home/ana/.nvm/versions/node/v20.11.0".into(), false),
            ]
        );
        let items = report.categories.iter().flat_map(|c| &c.items);
        assert!(
            items.clone().all(|i| !i.item.path.ends_with("v18")
                && i.item.toolchain.as_ref().is_none_or(|t| t.version != "18")),
            "no Item for the default 18"
        );
        let flagged = items
            .filter(|i| i.item.toolchain.as_ref().is_some_and(|t| t.unpinned))
            .count();
        assert_eq!(flagged, 1);
    }

    #[test]
    fn an_unknown_node_pin_suppresses_every_node_flag() {
        let lts = include_str!("../adapters/fixtures/pins/nvmrc-lts-commented.txt");
        let tree = node_16_and_20_tree().file_with("code/legacy/.nvmrc", lts);
        let report = report_of(&tree, nvm_default_18());
        assert_eq!(
            toolchain_flags(&report),
            [
                ("/home/ana/.nvm/versions/node/v16.20.2".into(), false),
                ("/home/ana/.nvm/versions/node/v20.11.0".into(), false),
            ]
        );
    }

    /// One version dir for each toolchain manager: its path under `HOME`,
    /// its subtree size and its mtime.
    const TOOLCHAIN_DIRS: [(&str, u64, i64); 6] = [
        (
            ".local/share/mise/installs/node/20.11.0",
            1100,
            1_700_000_001,
        ),
        (".asdf/installs/nodejs/20.11.0", 1200, 1_700_000_002),
        (".nvm/versions/node/v16.20.2", 1300, 1_700_000_003),
        (".pyenv/versions/3.11.9", 1400, 1_700_000_004),
        (".sdkman/candidates/java/21.0.2-tem", 1500, 1_700_000_005),
        (
            ".rustup/toolchains/stable-x86_64-unknown-linux-gnu",
            1600,
            1_700_000_006,
        ),
    ];

    fn six_managers_tree() -> Tree {
        TOOLCHAIN_DIRS
            .iter()
            .fold(Tree::new(HOME), |tree, &(rel, size, at)| {
                tree.file(&format!("{rel}/bin/tool"), size - 100)
                    .file(&format!("{rel}/lib/data"), 100)
                    .mtime(rel, at)
            })
    }

    fn host_running(commands: &[&str]) -> HostContext {
        HostContext {
            commands: commands.iter().map(|c| c.to_string()).collect(),
            ..HostContext::default()
        }
    }

    /// The Items of a Scan of the six-manager tree on `host`, one per
    /// version dir, in [`TOOLCHAIN_DIRS`] order.
    fn toolchain_items(host: &HostContext) -> Vec<Item> {
        let items =
            six_managers_tree().scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), host);
        assert_eq!(items.len(), TOOLCHAIN_DIRS.len(), "{items:?}");
        TOOLCHAIN_DIRS
            .iter()
            .map(|(rel, ..)| item_of(&items, &format!("{HOME}/{rel}")).clone())
            .collect()
    }

    #[test]
    fn every_toolchain_item_is_your_call_and_never_preselected() {
        let settings = Settings::default();
        let items = toolchain_items(&HostContext::default());
        for (item, &(rel, size, at)) in items.iter().zip(&TOOLCHAIN_DIRS) {
            assert_eq!(item.safety, Safety::YourCall, "{rel}");
            assert!(!preselected(item, NOW, &settings), "{rel}");
            let orphaned = Item {
                orphaned: true,
                ..item.clone()
            };
            assert!(!preselected(&orphaned, NOW, &settings), "{rel}");
            let toolchain = item.toolchain.as_ref().expect(rel);
            assert_eq!(toolchain.installed_at, Some(at), "{rel}");
            assert_eq!(item.size_bytes, size, "{rel}");
        }
    }

    #[test]
    fn nvm_and_sdkman_items_remove_their_exact_version_dir() {
        let items = toolchain_items(&host_running(&["nvm", "sdk"]));
        for path in [
            "/home/ana/.nvm/versions/node/v16.20.2",
            "/home/ana/.sdkman/candidates/java/21.0.2-tem",
        ] {
            assert_eq!(
                item_of(&items, path).clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(path)
                }
            );
        }
    }

    #[test]
    fn no_item_argv_starts_with_nvm_or_sdk() {
        let host = host_running(&["mise", "asdf", "nvm", "pyenv", "sdk", "rustup"]);
        let argv0: Vec<String> = toolchain_items(&host)
            .into_iter()
            .filter_map(|item| match item.clean {
                CleanMethod::ToolCommand { argv } | CleanMethod::ToolCommandAt { argv, .. } => {
                    argv.into_iter().next()
                }
                _ => None,
            })
            .collect();
        assert_eq!(argv0, ["mise", "asdf", "pyenv", "rustup"]);
    }

    fn tool_command(argv: &[&str]) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: argv.iter().map(|a| a.to_string()).collect(),
        }
    }

    fn removes_tree(path: &str) -> CleanMethod {
        CleanMethod::RemoveTree {
            path: PathBuf::from(path),
        }
    }

    #[test]
    fn toolchain_clean_commands_use_the_manager_argv() {
        let items = toolchain_items(&host_running(&["mise", "asdf", "pyenv", "rustup"]));
        let uninstall = |argv: &[&str], rel: &str| CleanMethod::ToolCommandAt {
            argv: argv.iter().map(|a| a.to_string()).collect(),
            path: PathBuf::from(format!("{HOME}/{rel}")),
        };
        let clean_of = |rel: &str| item_of(&items, &format!("{HOME}/{rel}")).clean.clone();
        assert_eq!(
            clean_of(".local/share/mise/installs/node/20.11.0"),
            uninstall(
                &["mise", "uninstall", "node@20.11.0"],
                ".local/share/mise/installs/node/20.11.0"
            )
        );
        assert_eq!(
            clean_of(".asdf/installs/nodejs/20.11.0"),
            uninstall(
                &["asdf", "uninstall", "nodejs", "20.11.0"],
                ".asdf/installs/nodejs/20.11.0"
            )
        );
        assert_eq!(
            clean_of(".pyenv/versions/3.11.9"),
            uninstall(
                &["pyenv", "uninstall", "-f", "3.11.9"],
                ".pyenv/versions/3.11.9"
            )
        );
        assert_eq!(
            clean_of(".rustup/toolchains/stable-x86_64-unknown-linux-gnu"),
            uninstall(
                &[
                    "rustup",
                    "toolchain",
                    "uninstall",
                    "stable-x86_64-unknown-linux-gnu"
                ],
                ".rustup/toolchains/stable-x86_64-unknown-linux-gnu"
            )
        );
    }

    #[test]
    fn toolchain_clean_falls_back_to_remove_tree() {
        // Without its program on the host.
        let items = toolchain_items(&HostContext::default());
        for rel in [
            ".local/share/mise/installs/node/20.11.0",
            ".asdf/installs/nodejs/20.11.0",
            ".pyenv/versions/3.11.9",
            ".rustup/toolchains/stable-x86_64-unknown-linux-gnu",
        ] {
            let path = format!("{HOME}/{rel}");
            assert_eq!(item_of(&items, &path).clean, removes_tree(&path), "{rel}");
        }

        // With every program on the host, but a used name that could be
        // read as an option, or a mise tool dir holding `-` or `@`.
        let unsafe_names = [
            ".local/share/mise/installs/node/-20.11.0",
            ".local/share/mise/installs/-node/20.11.0",
            ".local/share/mise/installs/npm-prettier/3.3.3",
            ".local/share/mise/installs/node@lts/20.11.0",
            ".asdf/installs/nodejs/-20.11.0",
            ".asdf/installs/-nodejs/20.11.0",
            ".pyenv/versions/-3.11.9",
            ".rustup/toolchains/-stable",
        ];
        let tree = unsafe_names.iter().fold(Tree::new(HOME), |tree, rel| {
            tree.file(&format!("{rel}/bin/tool"), 10)
        });
        let host = host_running(&["mise", "asdf", "pyenv", "rustup"]);
        let items = tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
        assert_eq!(items.len(), unsafe_names.len(), "{items:?}");
        for rel in unsafe_names {
            let path = format!("{HOME}/{rel}");
            assert_eq!(item_of(&items, &path).clean, removes_tree(&path), "{rel}");
        }
    }

    fn node_modules_items(items: &[Item]) -> Vec<&Item> {
        items
            .iter()
            .filter(|item| item.detector == node_modules::DETECTOR.id)
            .collect()
    }

    #[test]
    fn a_node_modules_beside_package_json_is_one_regenerating_build_artifact() {
        let tree = Tree::new(HOME)
            .file_with("code/app/package.json", "{}")
            .file("code/app/src/index.js", 40)
            .file("code/app/node_modules/left-pad/index.js", 100)
            .file("code/app/node_modules/left-pad/package.json", 20)
            .file("code/app/node_modules/.bin/tool", 5);
        let items = scan(&tree, REGISTRY);
        assert_eq!(items.len(), 1, "{items:?}");
        let item = &items[0];
        let path = PathBuf::from("/home/ana/code/app/node_modules");
        assert_eq!(item.path, path);
        assert_eq!(item.detector, "node-modules");
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::Regenerates);
        assert!(!item.orphaned);
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
        assert_eq!(
            item.clean.display(),
            "rm -rf --one-file-system -- /home/ana/code/app/node_modules"
        );
        assert_eq!(item.size_bytes, 125);
    }

    #[test]
    fn node_modules_staleness_reads_the_hidden_lockfile_else_the_one_beside() {
        let staleness_of = |tree: &Tree| {
            let items = scan(tree, REGISTRY);
            assert_eq!(ids(&items), ["node-modules"]);
            items[0].staleness.clone()
        };
        let beside = || {
            Tree::new(HOME)
                .file_with("code/app/package.json", "{}")
                .file("code/app/pnpm-lock.yaml", 10)
                .mtime("code/app/pnpm-lock.yaml", 1_600_000_000)
                .file("code/app/node_modules/a/index.js", 100)
        };
        let hidden = beside()
            .file("code/app/node_modules/.package-lock.json", 10)
            .mtime("code/app/node_modules/.package-lock.json", 1_700_000_000);
        assert_eq!(
            staleness_of(&hidden),
            Staleness::EvidenceMtime {
                file: ".package-lock.json".into(),
                at: 1_700_000_000
            }
        );
        assert_eq!(
            staleness_of(&beside()),
            Staleness::EvidenceMtime {
                file: "pnpm-lock.yaml".into(),
                at: 1_600_000_000
            }
        );
        let yarn = Tree::new(HOME)
            .file_with("code/web/package.json", "{}")
            .file("code/web/yarn.lock", 10)
            .mtime("code/web/yarn.lock", 1_500_000_000)
            .file("code/web/node_modules/a/index.js", 100);
        assert_eq!(
            staleness_of(&yarn),
            Staleness::EvidenceMtime {
                file: "yarn.lock".into(),
                at: 1_500_000_000
            }
        );
        let none = Tree::new(HOME)
            .file_with("code/app/package.json", "{}")
            .file("code/app/node_modules/a/index.js", 100);
        assert_eq!(staleness_of(&none), Staleness::Unknown);
    }

    #[test]
    fn nested_node_modules_inside_a_claimed_one_are_not_items_of_their_own() {
        let tree = Tree::new(HOME)
            .file_with("app/package.json", "{}")
            .file_with("app/node_modules/a/package.json", "{}")
            .file("app/node_modules/a/node_modules/b/x", 100)
            .file("app/node_modules/.pnpm/c/node_modules/d/x", 200);
        let items = scan(&tree, REGISTRY);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].detector, "node-modules");
        assert_eq!(items[0].path, PathBuf::from("/home/ana/app/node_modules"));
        assert_eq!(items[0].size_bytes, 2 + 100 + 200);
    }

    #[test]
    fn a_node_modules_without_package_json_beside_it_is_orphaned() {
        let tree = Tree::new(HOME)
            .file("code/old/node_modules/x", 100)
            .file_with("code/linked/real.json", "{}")
            .symlink("code/linked/package.json", "code/linked/real.json")
            .file("code/linked/node_modules/x", 100)
            .dir("code/dir/package.json")
            .file("code/dir/node_modules/x", 100)
            .file_with("code/live/package.json", "{}")
            .file("code/live/node_modules/x", 100);
        let items = scan(&tree, REGISTRY);
        let orphaned: Vec<(String, bool)> = node_modules_items(&items)
            .iter()
            .map(|item| (item.path.display().to_string(), item.orphaned))
            .collect();
        assert_eq!(
            orphaned,
            [
                ("/home/ana/code/dir/node_modules".into(), true),
                ("/home/ana/code/linked/node_modules".into(), true),
                ("/home/ana/code/live/node_modules".into(), false),
                ("/home/ana/code/old/node_modules".into(), true),
            ]
        );
        for item in node_modules_items(&items) {
            assert_eq!(item.safety, Safety::Regenerates);
            assert_eq!(item.category, Category::BuildArtifacts);
        }
    }

    #[test]
    fn a_venv_beside_any_one_manifest_is_one_regenerating_build_artifact() {
        for manifest in [
            "pyproject.toml",
            "uv.lock",
            "poetry.lock",
            "requirements-dev.txt",
        ] {
            let tree = Tree::new(HOME)
                .file(&format!("proj/{manifest}"), 20)
                .file("proj/.venv/pyvenv.cfg", 10)
                .file("proj/.venv/bin/python", 5)
                .file("proj/.venv/lib/python3.12/site-packages/x.py", 100);
            let items = scan(&tree, REGISTRY);
            assert_eq!(items.len(), 1, "{manifest}: {items:?}");
            let item = &items[0];
            let path = PathBuf::from("/home/ana/proj/.venv");
            assert_eq!(item.path, path, "{manifest}");
            assert_eq!(item.detector, python_venv::DETECTOR.id, "{manifest}");
            assert_eq!(item.category, Category::BuildArtifacts, "{manifest}");
            assert_eq!(item.safety, Safety::Regenerates, "{manifest}");
            assert_eq!(item.clean, CleanMethod::RemoveTree { path }, "{manifest}");
            assert_eq!(item.size_bytes, 115, "{manifest}");
        }
    }

    #[test]
    fn a_venv_with_no_manifest_beside_it_is_the_users_call_however_old() {
        let paths = [
            "scratch/venv/pyvenv.cfg",
            "scratch/venv/bin/python",
            "scratch/venv/lib/python3.12/site-packages/x.py",
        ];
        let mut tree = Tree::new(HOME);
        for path in paths {
            tree = tree.file(path, 10);
        }
        let old = NOW - 400 * DAY;
        for path in paths.iter().chain(&[
            "",
            "scratch",
            "scratch/venv",
            "scratch/venv/bin",
            "scratch/venv/lib",
            "scratch/venv/lib/python3.12",
            "scratch/venv/lib/python3.12/site-packages",
        ]) {
            tree = tree.mtime(path, old);
        }
        let items = scan(&tree, REGISTRY);
        assert_eq!(items.len(), 1, "{items:?}");
        let item = &items[0];
        assert_eq!(item.path, PathBuf::from("/home/ana/scratch/venv"));
        assert_eq!(item.detector, python_venv_unmanaged::DETECTOR.id);
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(
            item.staleness,
            Staleness::EvidenceMtime {
                file: "pyvenv.cfg".into(),
                at: old
            }
        );
        assert!(!preselected(item, NOW, &Settings::default()));
    }

    /// `~/proj`, a repository venv'd in place with `python -m venv .`.
    fn venvd_in_place_repository() -> Tree {
        Tree::new(HOME)
            .project("proj", repo("/home/ana/proj"))
            .dir("proj/.git")
            .file("proj/pyvenv.cfg", 10)
            .file("proj/bin/python", 5)
            .file("proj/src/app.py", 20)
            .file("proj/src/pkg/__pycache__/x.pyc", 30)
    }

    fn is_venv(item: &Item) -> bool {
        item.detector == python_venv::DETECTOR.id
            || item.detector == python_venv_unmanaged::DETECTOR.id
    }

    #[test]
    fn a_repository_venvd_in_place_is_never_a_venv_but_its_pycache_is_found() {
        let tree = venvd_in_place_repository().file("requirements.txt", 10);
        let items = scan(&tree, REGISTRY);
        assert!(
            items
                .iter()
                .all(|item| item.path != Path::new("/home/ana/proj") && !is_venv(item)),
            "{items:?}"
        );
        assert_eq!(
            by_path(&items),
            [(
                "/home/ana/proj/src/pkg/__pycache__".into(),
                python_pycache::DETECTOR.id
            )]
        );
    }

    #[test]
    fn a_repository_venvd_in_place_with_no_manifest_beside_it_is_never_a_venv() {
        let items = scan(&venvd_in_place_repository(), REGISTRY);
        assert!(
            items
                .iter()
                .all(|item| item.path != Path::new("/home/ana/proj") && !is_venv(item)),
            "{items:?}"
        );
    }

    #[test]
    fn a_project_holding_its_own_manifest_is_never_a_venv() {
        let tree = Tree::new(HOME)
            .file("requirements.txt", 10)
            .file("tool/pyvenv.cfg", 10)
            .file("tool/pyproject.toml", 10)
            .file("tool/bin/python", 5);
        let items = scan(&tree, REGISTRY);
        assert!(
            items
                .iter()
                .all(|item| item.path != Path::new("/home/ana/tool") && !is_venv(item)),
            "{items:?}"
        );
    }

    /// `tree` with `dir` venv'd in place beside the user's `tool.py`, every
    /// part of it last modified long ago.
    fn venvd_in_place_folder(tree: Tree, dir: &str) -> Tree {
        let old = NOW - 400 * DAY;
        let files = [
            "pyvenv.cfg",
            "bin/python",
            "lib/python3.12/site-packages/x.py",
            "tool.py",
        ];
        let mut tree = files
            .iter()
            .fold(tree, |tree, file| tree.file(&format!("{dir}/{file}"), 10));
        for rel in files.iter().chain(&[
            "bin",
            "lib",
            "lib/python3.12",
            "lib/python3.12/site-packages",
        ]) {
            tree = tree.mtime(&format!("{dir}/{rel}"), old);
        }
        tree.mtime(dir, old)
    }

    /// Asserts that no venv Item is claimed in `items` and none is
    /// pre-selected.
    fn assert_no_venv_and_none_preselected(items: &[Item]) {
        assert!(items.iter().all(|item| !is_venv(item)), "{items:?}");
        assert!(
            items
                .iter()
                .all(|item| !preselected(item, NOW, &Settings::default())),
            "{items:?}"
        );
    }

    #[test]
    fn a_folder_of_scripts_venvd_in_place_beside_a_manifest_is_never_a_venv() {
        let tree = venvd_in_place_folder(Tree::new(HOME).file("requirements.txt", 10), "scripts");
        assert_no_venv_and_none_preselected(&scan(&tree, REGISTRY));
        let alone = venvd_in_place_folder(Tree::new(HOME), "scripts");
        assert_no_venv_and_none_preselected(&scan(&alone, REGISTRY));
    }

    #[test]
    fn a_monorepo_sub_folder_venvd_in_place_is_never_a_venv_but_its_pycache_is_found() {
        let tree = Tree::new(HOME)
            .project("mono", repo("/home/ana/mono"))
            .dir("mono/.git")
            .file("mono/pyproject.toml", 10);
        let tree = venvd_in_place_folder(tree, "mono/tools");
        assert_no_venv_and_none_preselected(&scan(&tree, REGISTRY));
        let items = scan(
            &tree.file("mono/tools/__pycache__/tool.cpython-312.pyc", 30),
            REGISTRY,
        );
        assert!(items.iter().all(|item| !is_venv(item)), "{items:?}");
        assert!(
            items
                .iter()
                .any(|item| item.detector == python_pycache::DETECTOR.id),
            "{items:?}"
        );
    }

    #[test]
    fn a_venv_under_pyenv_versions_is_still_a_pyenv_version() {
        let tree = Tree::new(HOME)
            .file(".pyenv/versions/requirements.txt", 10)
            .file(".pyenv/versions/tools/pyvenv.cfg", 10)
            .file(".pyenv/versions/tools/bin/python", 5);
        let items = scan(&tree, REGISTRY);
        assert_eq!(
            by_path(&items),
            [("/home/ana/.pyenv/versions/tools".into(), pyenv::DETECTOR.id)]
        );
    }

    #[test]
    fn global_and_app_node_modules_are_never_claimed() {
        let outside_home = Tree::new("/")
            .file("usr/lib/node_modules/npm/package.json", 10)
            .file_with("opt/App/resources/app/package.json", "{}")
            .file("opt/App/resources/app/node_modules/a/index.js", 10);
        let npm = ".nvm/versions/node/v22.0.0/lib/node_modules/npm";
        let nvm = Tree::new(HOME)
            .file(&format!("{npm}/index.js"), 10)
            .file_with(&format!("{npm}/package.json"), "{}")
            .file_with(&format!("{npm}/npm-shrinkwrap.json"), "{}")
            .file(&format!("{npm}/node_modules/x/index.js"), 10);
        let in_home = Tree::new(HOME)
            .file(".local/lib/node_modules/npm/index.js", 10)
            .file_with(".vscode/extensions/ext/package.json", "{}")
            .file(".vscode/extensions/ext/node_modules/a/index.js", 10)
            .file(".npm/_npx/abc/node_modules/a/index.js", 10);
        let coc = Tree::new(HOME)
            .file_with(".config/coc/extensions/package.json", "{}")
            .file(".config/coc/extensions/node_modules/a/index.js", 10);
        let npm_prefix = Tree::new(HOME)
            .file_with("npm-global/lib/node_modules/pkg/package.json", "{}")
            .file(
                "npm-global/lib/node_modules/pkg/node_modules/a/index.js",
                10,
            );
        let repo = |root: &str| ProjectContext {
            repo_root: Some(PathBuf::from(root)),
            ..ProjectContext::default()
        };
        let host = HostContext::default();
        for (tree, project) in [
            (&outside_home, ProjectContext::default()),
            (&in_home, ProjectContext::default()),
            (&in_home, repo(HOME)),
            (&coc, repo("/home/ana/.config")),
            (&npm_prefix, ProjectContext::default()),
            (&nvm, ProjectContext::default()),
            (&nvm, repo("/home/ana/.nvm")),
        ] {
            let items = tree.scan(REGISTRY, &project, Path::new(HOME), &host);
            assert_eq!(node_modules_items(&items), Vec::<&Item>::new());
        }
    }

    #[test]
    fn an_electron_app_unpacked_under_home_is_never_claimed() {
        // A lockfile beside it would pre-select it if it were claimed.
        let vscode = Tree::new(HOME)
            .file_with(
                "Downloads/VSCode-linux-x64/resources/app/package.json",
                "{}",
            )
            .file_with(
                "Downloads/VSCode-linux-x64/resources/app/package-lock.json",
                "{}",
            )
            .file(
                "Downloads/VSCode-linux-x64/resources/app/node_modules/a/index.js",
                10,
            );
        let unpacked = "Applications/Obsidian/resources/app.asar.unpacked";
        let obsidian = Tree::new(HOME)
            .file_with(&format!("{unpacked}/package.json"), "{}")
            .file(&format!("{unpacked}/node_modules/a/index.js"), 10);
        let host = HostContext::default();
        for tree in [&vscode, &obsidian] {
            for project in [ProjectContext::default(), repo(HOME)] {
                let items = tree.scan(REGISTRY, &project, Path::new(HOME), &host);
                assert_eq!(node_modules_items(&items), Vec::<&Item>::new());
            }
        }
    }

    #[test]
    fn a_plugin_managers_clone_under_a_dot_directory_is_never_claimed() {
        let lazy = ".local/share/nvim/lazy/markdown-preview.nvim";
        let markdown_preview = Tree::new(HOME)
            .file_with(&format!("{lazy}/app/package.json"), "{}")
            .file_with(&format!("{lazy}/app/package-lock.json"), "{}")
            .file(&format!("{lazy}/app/node_modules/a/index.js"), 10);
        let coc = Tree::new(HOME)
            .file_with(".vim/plugged/coc.nvim/package.json", "{}")
            .file(".vim/plugged/coc.nvim/node_modules/a/index.js", 10);
        let host = HostContext::default();
        for (tree, root) in [
            (&markdown_preview, format!("{HOME}/{lazy}")),
            (&coc, format!("{HOME}/.vim/plugged/coc.nvim")),
        ] {
            let items = tree.scan(REGISTRY, &repo(&root), Path::new(HOME), &host);
            assert_eq!(node_modules_items(&items), Vec::<&Item>::new());
        }
    }

    #[test]
    fn a_monorepo_package_named_lib_is_claimed_only_in_a_repo() {
        let tree = Tree::new(HOME)
            .file_with("code/mono/packages/lib/package.json", "{}")
            .file("code/mono/packages/lib/node_modules/a/index.js", 10)
            .file(
                "code/mono/packages/lib/node_modules/a/node_modules/b/index.js",
                10,
            );
        let host = HostContext::default();
        let items = tree.scan(
            REGISTRY,
            &repo("/home/ana/code/mono"),
            Path::new(HOME),
            &host,
        );
        let paths: Vec<&Path> = node_modules_items(&items)
            .iter()
            .map(|item| item.path.as_path())
            .collect();
        assert_eq!(
            paths,
            [Path::new("/home/ana/code/mono/packages/lib/node_modules")]
        );
        let items = tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
        assert_eq!(node_modules_items(&items), Vec::<&Item>::new());
    }

    #[test]
    fn a_node_modules_holding_a_cachedir_tag_is_a_node_modules_item() {
        let tree = Tree::new(HOME)
            .file_with("code/app/package.json", "{}")
            .file_with("code/app/node_modules/CACHEDIR.TAG", &tag())
            .file("code/app/node_modules/a/index.js", 100);
        let items = scan(&tree, REGISTRY);
        assert_eq!(
            by_path(&items),
            [("/home/ana/code/app/node_modules".into(), "node-modules")]
        );
    }

    fn repo(root: &str) -> ProjectContext {
        ProjectContext {
            repo_root: Some(PathBuf::from(root)),
            ..ProjectContext::default()
        }
    }

    #[test]
    fn a_directory_takes_the_project_of_its_longest_prefix() {
        let projects = [
            ("code", repo("/home/ana/code")),
            ("code/main", repo("/home/ana/code/main")),
        ];
        let root_of =
            |rel: &str| project_for(&projects, Path::new(rel)).and_then(|p| p.repo_root.clone());
        assert_eq!(root_of("code/main"), Some("/home/ana/code/main".into()));
        assert_eq!(
            root_of("code/main/node_modules"),
            Some("/home/ana/code/main".into())
        );
        // Component-wise: `code/mainline` is not under `code/main`.
        assert_eq!(root_of("code/mainline"), Some("/home/ana/code".into()));
        assert_eq!(root_of("code"), Some("/home/ana/code".into()));
        assert_eq!(root_of("scratch"), None);
        assert_eq!(root_of(""), None);
        let everywhere = [("", repo("/home/ana"))];
        assert_eq!(
            project_for(&everywhere, Path::new("")).and_then(|p| p.repo_root.clone()),
            Some("/home/ana".into())
        );
    }

    #[test]
    fn node_modules_items_are_grouped_by_their_project() {
        let tree = Tree::new(HOME)
            .file_with("code/main/package.json", "{}")
            .file("code/main/node_modules/x", 10)
            .file_with("code/main-wt/package.json", "{}")
            .file("code/main-wt/node_modules/x", 10)
            .file_with("agents/task/package.json", "{}")
            .file("agents/task/node_modules/x", 10)
            .file_with("scratch/package.json", "{}")
            .file("scratch/node_modules/x", 10);
        let worktree = ProjectContext {
            worktree_of: Some(PathBuf::from("/home/ana/code/main")),
            ..repo("/home/ana/code/main-wt")
        };
        let agent = ProjectContext {
            under_agent_checkout: true,
            ..repo("/home/ana/agents/task")
        };
        let projects = [
            ("code/main", repo("/home/ana/code/main")),
            ("code/main-wt", worktree),
            ("agents/task", agent),
        ];
        let items = tree.scan_in(
            REGISTRY,
            &projects,
            Path::new(HOME),
            &HostContext::default(),
        );
        let groups: Vec<(String, Option<ProjectGroup>)> = node_modules_items(&items)
            .into_iter()
            .map(|item| (item.path.display().to_string(), item.project.clone()))
            .collect();
        assert_eq!(
            groups,
            [
                (
                    "/home/ana/agents/task/node_modules".into(),
                    Some(ProjectGroup::AgentCheckout {
                        repo_root: Some("/home/ana/agents/task".into())
                    })
                ),
                (
                    "/home/ana/code/main/node_modules".into(),
                    Some(ProjectGroup::Repo {
                        repo_root: "/home/ana/code/main".into()
                    })
                ),
                (
                    "/home/ana/code/main-wt/node_modules".into(),
                    Some(ProjectGroup::Worktree {
                        repo_root: "/home/ana/code/main-wt".into(),
                        worktree_of: "/home/ana/code/main".into(),
                    })
                ),
                ("/home/ana/scratch/node_modules".into(), None),
            ]
        );
    }

    /// The Item `detector` makes of `tree` scanned from home on `host`.
    fn cache_item(tree: &Tree, detector: &Detector, host: &HostContext) -> Item {
        tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), host)
            .into_iter()
            .find(|item| item.detector == detector.id)
            .unwrap_or_else(|| panic!("{} claims its cache", detector.id))
    }

    fn host_with(command: &str) -> HostContext {
        HostContext {
            commands: BTreeSet::from([command.to_string()]),
            ..HostContext::default()
        }
    }

    #[test]
    fn the_npm_cache_is_cleaned_by_npm() {
        let tree = Tree::new(HOME).file(".npm/_cacache/index-v5/x", 10);
        let item = cache_item(&tree, &npm::DETECTOR, &host_with("npm"));
        assert_eq!(item.path, PathBuf::from("/home/ana/.npm/_cacache"));
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(
            item.clean.display(),
            "npm cache clean --force --cache /home/ana/.npm"
        );
    }

    #[test]
    fn the_pnpm_store_is_pruned_by_pnpm() {
        let tree = Tree::new(HOME).file(".local/share/pnpm/store/v10/files/x", 10);
        let item = cache_item(&tree, &pnpm::DETECTOR, &host_with("pnpm"));
        assert_eq!(
            item.path,
            PathBuf::from("/home/ana/.local/share/pnpm/store")
        );
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(
            item.clean.display(),
            "pnpm store prune --store-dir /home/ana/.local/share/pnpm/store"
        );
    }

    #[test]
    fn a_versioned_pnpm_store_without_a_host_path_is_one_item_at_the_store_root() {
        let tree = Tree::new(HOME)
            .file(".local/share/pnpm/store/v10/files/x", 10)
            .file(".local/share/pnpm/store/v10/index/y", 20);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        assert_eq!(
            by_path(&items),
            [("/home/ana/.local/share/pnpm/store".into(), "pnpm")]
        );
        assert_eq!(items[0].size_bytes, 30);
    }

    #[test]
    fn the_yarn_cache_is_cleaned_by_yarn() {
        let tree = Tree::new(HOME).file(".cache/yarn/v6/x", 10);
        let item = cache_item(&tree, &yarn::DETECTOR, &host_with("yarn"));
        assert_eq!(item.path, PathBuf::from("/home/ana/.cache/yarn"));
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(
            item.clean.display(),
            "yarn cache clean --cache-folder /home/ana/.cache/yarn"
        );
    }

    #[test]
    fn the_yarn_cache_is_claimed_by_yarn_not_the_remainder_or_a_cache_tag() {
        let tree = Tree::new(HOME)
            .file_with(".cache/yarn/CACHEDIR.TAG", &tag())
            .file(".cache/yarn/v6/x", 10)
            .file(".cache/foo/blob", 20);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &host_with("yarn"),
        );
        assert_eq!(by_path(&items), [("/home/ana/.cache/yarn".into(), "yarn")]);
        let rest = remainder(Path::new(HOME), &tree.cache_entries(".cache"), &items);
        assert_eq!(
            rest.iter().map(|i| i.clean.display()).collect::<Vec<_>>(),
            ["rm -rf --one-file-system -- /home/ana/.cache/foo"]
        );
    }

    #[test]
    fn the_uv_cache_is_cleaned_by_uv_with_its_cache_pinned_and_plannable() {
        let tree = Tree::new(HOME).file(".cache/uv/wheels-v5/x", 10);
        let item = cache_item(&tree, &uv::DETECTOR, &host_with("uv"));
        assert_eq!(item.path, PathBuf::from("/home/ana/.cache/uv"));
        assert_eq!(item.detector, "uv");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: ["uv", "cache", "clean", "--cache-dir", "/home/ana/.cache/uv"]
                    .map(String::from)
                    .to_vec(),
            }
        );
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], vec![item]);
        let ids: Vec<_> = scan.items().map(|(id, _)| id).collect();
        assert!(
            Plan::from_selection(&scan, &ids, &[]).is_ok(),
            "{:?}",
            Plan::from_selection(&scan, &ids, &[]).err()
        );
    }

    #[test]
    fn the_uv_cache_is_claimed_by_uv_not_the_remainder_or_a_cache_tag() {
        let tree = Tree::new(HOME)
            .file_with(".cache/uv/CACHEDIR.TAG", &tag())
            .file(".cache/uv/wheels-v5/x", 10)
            .file(".cache/foo/blob", 20);
        for host in [host_with("uv"), HostContext::default()] {
            let items = tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
            assert_eq!(by_path(&items), [("/home/ana/.cache/uv".into(), "uv")]);
            let rest = remainder(Path::new(HOME), &tree.cache_entries(".cache"), &items);
            assert_eq!(
                rest.iter().map(|i| i.clean.display()).collect::<Vec<_>>(),
                ["rm -rf --one-file-system -- /home/ana/.cache/foo"]
            );
        }
        let item = cache_item(&tree, &uv::DETECTOR, &HostContext::default());
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/ana/.cache/uv")
            }
        );
    }

    #[test]
    fn the_pip_cache_is_purged_by_pip_with_its_cache_pinned_and_plannable() {
        let tree = Tree::new(HOME).file(".cache/pip/http-v2/x", 10);
        let item = cache_item(&tree, &pip::DETECTOR, &host_with("pip"));
        assert_eq!(item.path, PathBuf::from("/home/ana/.cache/pip"));
        assert_eq!(item.detector, "pip");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: [
                    "pip",
                    "cache",
                    "purge",
                    "--cache-dir",
                    "/home/ana/.cache/pip"
                ]
                .map(String::from)
                .to_vec(),
            }
        );
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], vec![item]);
        let ids: Vec<_> = scan.items().map(|(id, _)| id).collect();
        assert!(
            Plan::from_selection(&scan, &ids, &[]).is_ok(),
            "{:?}",
            Plan::from_selection(&scan, &ids, &[]).err()
        );
    }

    #[test]
    fn the_pip_cache_is_claimed_by_pip_not_the_remainder_or_a_cache_tag() {
        let tree = Tree::new(HOME)
            .file_with(".cache/pip/CACHEDIR.TAG", &tag())
            .file(".cache/pip/http-v2/x", 10)
            .file(".cache/foo/blob", 20);
        for host in [host_with("pip"), HostContext::default()] {
            let items = tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
            assert_eq!(by_path(&items), [("/home/ana/.cache/pip".into(), "pip")]);
            let rest = remainder(Path::new(HOME), &tree.cache_entries(".cache"), &items);
            assert_eq!(
                rest.iter().map(|i| i.clean.display()).collect::<Vec<_>>(),
                ["rm -rf --one-file-system -- /home/ana/.cache/foo"]
            );
        }
        let item = cache_item(&tree, &pip::DETECTOR, &HostContext::default());
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/ana/.cache/pip")
            }
        );
    }

    /// Whether `from_selection` plans every Item of `items`, as the Scan of
    /// [`HOME`] on a single `/` Volume.
    fn plans_all(items: Vec<Item>) -> Result<Plan, crate::domain::PlanError> {
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let ids: Vec<_> = scan.items().map(|(id, _)| id).collect();
        Plan::from_selection(&scan, &ids, &[])
    }

    #[test]
    fn the_poetry_cache_is_removed_by_child_and_its_venvs_are_left_to_the_user() {
        const VENV: &str = ".cache/pypoetry/virtualenvs/proj-x-py3.12";
        let tree = Tree::new(HOME)
            .file(".cache/pypoetry/cache/repositories/PyPI/x", 10)
            .file(".cache/pypoetry/artifacts/ab/x.whl", 20)
            .file(&format!("{VENV}/pyvenv.cfg"), 1)
            .file(&format!("{VENV}/bin/python"), 30)
            .file(&format!("{VENV}/lib/python3.12/site-packages/x.py"), 40)
            .file(".cache/foo/blob", 50);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &host_with("poetry"),
        );
        assert_eq!(
            by_path(&items),
            [
                ("/home/ana/.cache/pypoetry/artifacts".into(), "poetry"),
                ("/home/ana/.cache/pypoetry/cache".into(), "poetry"),
                (format!("{HOME}/{VENV}"), "python-venv-unmanaged"),
            ]
        );
        let ours: Vec<Item> = items
            .iter()
            .filter(|i| i.detector == poetry::DETECTOR.id)
            .cloned()
            .collect();
        for item in &ours {
            assert_eq!(item.category, Category::PackageCaches);
            assert_eq!(item.safety, Safety::Regenerates);
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: item.path.clone()
                }
            );
        }
        let venv = items
            .iter()
            .find(|i| i.detector == python_venv_unmanaged::DETECTOR.id)
            .expect("the venv is listed");
        assert_eq!(venv.safety, Safety::YourCall);
        let rest = remainder(Path::new(HOME), &tree.cache_entries(".cache"), &items);
        assert_eq!(
            rest.iter().map(|i| i.clean.display()).collect::<Vec<_>>(),
            ["rm -rf --one-file-system -- /home/ana/.cache/foo"]
        );
        let plan = plans_all(ours);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    #[test]
    fn the_conda_package_cache_is_cleaned_by_conda_and_plannable() {
        let tree = Tree::new(HOME)
            .file("miniconda3/pkgs/numpy-1.26.4-py311/x", 10)
            .file(".conda/pkgs/urls.txt", 1);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &host_with("conda"),
        );
        let ours: Vec<Item> = items
            .iter()
            .filter(|i| i.detector == conda_pkgs::DETECTOR.id)
            .cloned()
            .collect();
        assert_eq!(
            by_path(&ours),
            [
                ("/home/ana/.conda/pkgs".into(), "conda-pkgs"),
                ("/home/ana/miniconda3/pkgs".into(), "conda-pkgs"),
            ]
        );
        for item in &ours {
            assert_eq!(item.category, Category::PackageCaches);
            assert_eq!(item.safety, Safety::Regenerates);
            assert_eq!(
                item.clean,
                CleanMethod::ToolCommand {
                    argv: ["conda", "clean", "--all", "-y"].map(String::from).to_vec(),
                }
            );
        }
        // Both run the same command, which names no tree: one Step.
        let plan = plans_all(ours).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(plan.steps().len(), 1);
        assert_eq!(plan.steps()[0].item_ids().len(), 2);
        let item = cache_item(&tree, &conda_pkgs::DETECTOR, &HostContext::default());
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: item.path.clone()
            }
        );
    }

    #[test]
    fn each_conda_env_is_its_own_unselected_item_removed_by_its_prefix() {
        let tree = Tree::new(HOME)
            .file("miniconda3/envs/ml/bin/python", 10)
            .file("miniconda3/envs/web/bin/python", 20)
            .file(".conda/envs/tool/x", 30)
            .file("miniconda3/bin/conda", 1);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &host_with("conda"),
        );
        let ours: Vec<Item> = items
            .iter()
            .filter(|i| i.detector == conda_env::DETECTOR.id)
            .cloned()
            .collect();
        assert_eq!(
            by_path(&ours),
            [
                ("/home/ana/.conda/envs/tool".into(), "conda-env"),
                ("/home/ana/miniconda3/envs/ml".into(), "conda-env"),
                ("/home/ana/miniconda3/envs/web".into(), "conda-env"),
            ],
            "{items:?}"
        );
        for item in &ours {
            assert_eq!(item.safety, Safety::YourCall);
            assert!(!preselected(item, 1_800_000_000, &Settings::default()));
            let prefix = item.path.to_str().expect("a UTF-8 path");
            assert_eq!(
                item.clean,
                CleanMethod::ToolCommand {
                    argv: ["conda", "env", "remove", "-y", "--prefix", prefix]
                        .map(String::from)
                        .to_vec(),
                }
            );
        }
        let plan = plans_all(ours).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(plan.steps().len(), 3);
    }

    #[test]
    fn the_bun_cache_is_cleaned_by_bun() {
        let tree = Tree::new(HOME).file(".bun/install/cache/x", 10);
        let item = cache_item(&tree, &bun::DETECTOR, &host_with("bun"));
        assert_eq!(item.path, PathBuf::from("/home/ana/.bun/install/cache"));
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.clean.display(), "bun pm cache rm");
    }

    // Captured `go env GOCACHE` / `go env GOMODCACHE` stdout.
    const GO_ENV_GOCACHE: &str = include_str!("../adapters/fixtures/go-env-gocache.txt");
    const GO_ENV_GOMODCACHE: &str = include_str!("../adapters/fixtures/go-env-gomodcache.txt");
    const GO_ENV_GOCACHE_OFF: &str = include_str!("../adapters/fixtures/go-env-gocache-off.txt");

    /// The host the go probe gives from `gocache` and `gomodcache` stdout,
    /// with `go` on `PATH` when `go` is set.
    fn go_host(go: bool, gocache: &str, gomodcache: &str) -> HostContext {
        let mut tool_paths = BTreeMap::new();
        for (key, stdout) in [(GO_BUILD_CACHE, gocache), (GO_MOD_CACHE, gomodcache)] {
            if let Some(path) = crate::adapters::go_env::path(stdout) {
                tool_paths.insert(key.to_string(), path);
            }
        }
        HostContext {
            commands: if go {
                BTreeSet::from(["go".to_string()])
            } else {
                BTreeSet::new()
            },
            tool_paths,
            ..HostContext::default()
        }
    }

    fn go_tree() -> Tree {
        Tree::new(HOME)
            .file(".cache/go-build/00/x-d", 10)
            .file(".cache/go-build/README", 1)
            .file("go/pkg/mod/cache/download/x.zip", 20)
            .file("go/pkg/mod/golang.org/x/text@v0.1.0/go.mod", 30)
            .file("go/pkg/sumdb/sum.golang.org/latest", 5)
            .file("go/bin/gopls", 40)
            .file("src/app/go.mod", 1)
    }

    #[test]
    fn the_go_caches_the_probe_reported_are_cleaned_by_go_and_plannable() {
        let host = go_host(true, GO_ENV_GOCACHE, GO_ENV_GOMODCACHE);
        let items = go_tree().scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
        assert_eq!(
            by_path(&items),
            [
                ("/home/ana/.cache/go-build".into(), go_build::DETECTOR.id),
                ("/home/ana/go/pkg/mod".into(), go_mod::DETECTOR.id),
            ]
        );
        let shown: Vec<_> = items
            .iter()
            .map(|i| (i.clean.commands(), i.clean.display()))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    vec![["go", "clean", "-cache"].map(String::from).to_vec()],
                    "go clean -cache  # /home/ana/.cache/go-build".to_string()
                ),
                (
                    vec![["go", "clean", "-modcache"].map(String::from).to_vec()],
                    "go clean -modcache  # /home/ana/go/pkg/mod".to_string()
                ),
            ]
        );
        let rest = remainder(Path::new(HOME), &go_tree().cache_entries(".cache"), &items);
        assert!(rest.is_empty(), "{rest:?}");
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let ids: Vec<_> = scan.items().map(|(id, _)| id).collect();
        let plan = Plan::from_selection(&scan, &ids, &[]);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    #[test]
    fn a_probe_resolved_go_cache_is_claimed_instead_of_the_default() {
        let tree = Tree::new("/")
            .file("data/go-build/00/x-d", 10)
            .file("data/gomod/cache/download/x.zip", 20)
            .file("home/ana/.cache/go-build/00/x-d", 10)
            .file("home/ana/go/pkg/mod/cache/download/x.zip", 20);
        let host = go_host(true, "/data/go-build\n", "/data/gomod\n");
        let items = tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
        let go: Vec<_> = items
            .iter()
            .filter(|i| i.detector.starts_with("go-"))
            .map(|i| (i.path.display().to_string(), i.clean.commands()))
            .collect();
        assert_eq!(
            go,
            [
                (
                    "/data/go-build".to_string(),
                    vec![["go", "clean", "-cache"].map(String::from).to_vec()]
                ),
                (
                    "/data/gomod".to_string(),
                    vec![["go", "clean", "-modcache"].map(String::from).to_vec()]
                ),
            ]
        );
    }

    #[test]
    fn without_the_go_probe_the_module_cache_is_made_writable_then_removed() {
        let path = "/home/ana/go/pkg/mod";
        let want = vec![
            ["chmod", "-R", "u+w", "--", path]
                .map(String::from)
                .to_vec(),
            ["rm", "-rf", "--one-file-system", "--", path]
                .map(String::from)
                .to_vec(),
        ];
        for go in [true, false] {
            // GOCACHE=off and a failed GOMODCACHE probe report nothing.
            let host = go_host(go, GO_ENV_GOCACHE_OFF, "");
            assert!(host.tool_paths.is_empty());
            let items =
                go_tree().scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
            assert_eq!(
                by_path(&items),
                [
                    ("/home/ana/.cache/go-build".into(), go_build::DETECTOR.id),
                    (path.into(), go_mod::DETECTOR.id),
                ],
                "go on PATH: {go}"
            );
            assert_eq!(
                items[0].clean.display(),
                "rm -rf --one-file-system -- /home/ana/.cache/go-build"
            );
            assert_eq!(items[1].clean.commands(), want, "go on PATH: {go}");
            let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
            let ids: Vec<_> = scan.items().map(|(id, _)| id).collect();
            let plan = Plan::from_selection(&scan, &ids, &[]);
            assert!(plan.is_ok(), "{:?}", plan.err());
        }
    }

    #[test]
    fn a_probe_resolved_store_is_claimed_and_shown_instead_of_the_default() {
        let cases: [(&Detector, &str, Tree, &str, &str, &str); 2] = [
            (
                &pnpm::DETECTOR,
                PNPM_STORE,
                Tree::new(HOME).file(".local/share/pnpm/store/v10/files/x", 10),
                "/home/ana/.local/share/pnpm/store/v10",
                "/home/ana/.local/share/pnpm/store",
                "pnpm store prune --store-dir /home/ana/.local/share/pnpm/store",
            ),
            (
                &yarn::DETECTOR,
                YARN_CACHE,
                Tree::new(HOME).file(".cache/yarn/v6/x", 10),
                "/home/ana/.cache/yarn/v6",
                "/home/ana/.cache/yarn",
                "yarn cache clean --cache-folder /home/ana/.cache/yarn",
            ),
        ];
        for (detector, key, tree, resolved, default, display) in cases {
            let host = HostContext {
                tool_paths: BTreeMap::from([(key.to_string(), PathBuf::from(resolved))]),
                ..host_with(detector.id)
            };
            let items = tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
            let item = cache_item(&tree, detector, &host);
            assert_eq!(item.path, PathBuf::from(resolved), "{}", detector.id);
            assert_eq!(item.clean.display(), display, "{}", detector.id);
            assert!(
                items.iter().all(|i| i.path != Path::new(default)),
                "{}: {:?}",
                detector.id,
                by_path(&items)
            );
            let rest = remainder(Path::new(HOME), &tree.cache_entries(".cache"), &items);
            assert!(rest.is_empty(), "{}: {rest:?}", detector.id);
        }
    }

    #[test]
    fn a_package_cache_without_its_tool_is_removed_as_the_shown_tree() {
        let cases: [(&Detector, Tree, &str); 6] = [
            (
                &npm::DETECTOR,
                Tree::new(HOME).file(".npm/_cacache/index-v5/x", 10),
                "/home/ana/.npm/_cacache",
            ),
            (
                &pnpm::DETECTOR,
                Tree::new(HOME).file(".local/share/pnpm/store/v10/files/x", 10),
                "/home/ana/.local/share/pnpm/store",
            ),
            (
                &yarn::DETECTOR,
                Tree::new(HOME).file(".cache/yarn/v6/x", 10),
                "/home/ana/.cache/yarn",
            ),
            (
                &bun::DETECTOR,
                Tree::new(HOME).file(".bun/install/cache/x", 10),
                "/home/ana/.bun/install/cache",
            ),
            (
                &uv::DETECTOR,
                Tree::new(HOME).file(".cache/uv/wheels-v5/x", 10),
                "/home/ana/.cache/uv",
            ),
            (
                &pip::DETECTOR,
                Tree::new(HOME).file(".cache/pip/http-v2/x", 10),
                "/home/ana/.cache/pip",
            ),
        ];
        for (detector, tree, path) in cases {
            let item = cache_item(&tree, detector, &HostContext::default());
            assert_eq!(item.path, PathBuf::from(path), "{}", detector.id);
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: item.path.clone()
                },
                "{}",
                detector.id
            );
            assert_eq!(
                item.clean.display(),
                format!("rm -rf --one-file-system -- {path}"),
                "{}",
                detector.id
            );
        }
    }

    /// The Scan's `python-pycache` Items as the engine lists them: through
    /// `category_result`, which folds each repository's into one.
    fn folded_pycache(items: Vec<Item>) -> Vec<Item> {
        let d = &python_pycache::DETECTOR;
        let found = Findings {
            items: items
                .into_iter()
                .filter(|item| item.detector == d.id)
                .map(|item| (item, true))
                .collect(),
            ..Findings::default()
        };
        category_result(d.id, d.category, d.label, found, NOW, &Settings::default())
            .items
            .into_iter()
            .map(|scanned| scanned.item)
            .collect()
    }

    fn pycache_argv(paths: &[&str]) -> CleanMethod {
        let mut argv = vec!["rm", "-rf", "--one-file-system", "--"];
        argv.extend(paths);
        tool_command(&argv)
    }

    #[test]
    fn fifty_pycache_dirs_in_one_repository_are_one_plannable_item() {
        let mut tree = Tree::new(HOME).project("proj", repo("/home/ana/proj"));
        let mut paths = BTreeSet::new();
        let mut total = 0;
        for depth in 0..50u64 {
            let parents: String = (0..depth).map(|d| format!("p{d}/")).collect();
            let dir = format!("proj/{parents}__pycache__");
            let size = 100 + depth;
            tree = tree.file(&format!("{dir}/m{depth}.cpython-312.pyc"), size);
            paths.insert(Path::new(HOME).join(&dir));
            total += size;
        }
        assert_eq!(paths.len(), 50);

        let items = folded_pycache(scan(&tree, REGISTRY));
        assert_eq!(items.len(), 1, "{items:?}");
        let item = &items[0];
        assert_eq!(item.size_bytes, total);
        let mut argv = ["rm", "-rf", "--one-file-system", "--"]
            .map(String::from)
            .to_vec();
        argv.extend(paths.iter().map(|p| p.display().to_string()));
        assert_eq!(item.clean, CleanMethod::ToolCommand { argv });
        assert_eq!(item.path, PathBuf::from("/home/ana/proj"));
        assert_eq!(item.detector, python_pycache::DETECTOR.id);
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::Regenerates);

        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let (id, _) = scan.items().next().unwrap();
        let plan = Plan::from_selection(&scan, &[id], &[]);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    #[test]
    fn installed_and_out_of_repository_pycache_dirs_are_never_claimed() {
        let tree = Tree::new(HOME)
            .project("proj", repo("/home/ana/proj"))
            .file("proj/src/__pycache__/m.pyc", 10)
            .file(
                "proj/env/lib/python3.12/site-packages/x/__pycache__/a.pyc",
                20,
            )
            .file("proj/deb/dist-packages/y/__pycache__/b.pyc", 30)
            .file("scratch/__pycache__/c.pyc", 40);
        let scanned = scan(&tree, REGISTRY);
        assert_eq!(
            by_path(&scanned),
            [(
                "/home/ana/proj/src/__pycache__".into(),
                python_pycache::DETECTOR.id
            )]
        );

        let items = folded_pycache(scanned);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].path, PathBuf::from("/home/ana/proj"));
        assert_eq!(items[0].size_bytes, 10);
        assert_eq!(
            items[0].clean,
            pycache_argv(&["/home/ana/proj/src/__pycache__"])
        );
    }

    #[test]
    fn two_repositories_give_two_pycache_items() {
        let tree = Tree::new(HOME)
            .project("a", repo("/home/ana/a"))
            .project("b", repo("/home/ana/b"))
            .file("a/__pycache__/m.pyc", 10)
            .file("a/pkg/__pycache__/m.pyc", 20)
            .file("b/__pycache__/m.pyc", 5);
        let items = folded_pycache(scan(&tree, REGISTRY));
        let shown: Vec<(String, u64, CleanMethod)> = items
            .into_iter()
            .map(|item| (item.path.display().to_string(), item.size_bytes, item.clean))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "/home/ana/a".into(),
                    30,
                    pycache_argv(&["/home/ana/a/__pycache__", "/home/ana/a/pkg/__pycache__"])
                ),
                (
                    "/home/ana/b".into(),
                    5,
                    pycache_argv(&["/home/ana/b/__pycache__"])
                ),
            ]
        );
    }

    #[test]
    fn a_repository_under_the_cache_keeps_its_entry_out_of_the_remainder() {
        let tree = Tree::new(HOME)
            .project(".cache/x/repo", repo("/home/ana/.cache/x/repo"))
            .file(".cache/x/repo/pkg/__pycache__/m.pyc", 10)
            .file(".cache/foo/blob", 20);
        let claimed = scan(&tree, REGISTRY);
        assert_eq!(
            by_path(&claimed),
            [(
                "/home/ana/.cache/x/repo/pkg/__pycache__".into(),
                python_pycache::DETECTOR.id
            )]
        );

        // The engine runs the remainder on the per-directory Items, before the fold.
        let rest = remainder(Path::new(HOME), &tree.cache_entries(".cache"), &claimed);
        assert_eq!(rest.len(), 1, "{rest:?}");
        assert_eq!(rest[0].path, PathBuf::from("/home/ana/.cache"));
        assert_eq!(
            rest[0].clean.display(),
            "rm -rf --one-file-system -- /home/ana/.cache/foo"
        );

        let items = folded_pycache(claimed);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].path, PathBuf::from("/home/ana/.cache/x/repo"));
        assert_eq!(
            items[0].clean,
            pycache_argv(&["/home/ana/.cache/x/repo/pkg/__pycache__"])
        );
    }

    #[test]
    fn files_lists_every_reachable_regular_file_but_not_across_a_link_or_device() {
        let tree = Tree::new(HOME)
            .file("a.qcow2", 10)
            .file("vms/b.vdi", 20)
            .dir("vms/empty")
            .dir_on("mnt", 2)
            .file("mnt/c.vmdk", 30)
            .file("real/d.vhd", 40)
            .mtime("real/d.vhd", 1_700_000_000)
            .symlink("link", "real");
        let files: Vec<_> = tree
            .files()
            .into_iter()
            .map(|f| (f.path, f.size_bytes, f.modified))
            .collect();
        assert_eq!(
            files,
            [
                (PathBuf::from("/home/ana/a.qcow2"), 10, None),
                (
                    PathBuf::from("/home/ana/real/d.vhd"),
                    40,
                    Some(1_700_000_000)
                ),
                (PathBuf::from("/home/ana/vms/b.vdi"), 20, None),
            ]
        );
    }

    /// A home holding Gradle's and Maven's caches, a Gradle project `proj-g`
    /// and a Maven project `proj-m`.
    fn jvm_home() -> Tree {
        Tree::new(HOME)
            .file(".gradle/caches/modules-2/files-2.1/x.jar", 10)
            .file(".gradle/wrapper/dists/gradle-8.10-bin/x.zip", 20)
            .file(".gradle/daemon/8.10/daemon.log", 1)
            .file(".gradle/gradle.properties", 1)
            .file(".m2/repository/org/x/x.jar", 30)
            .file(".m2/settings.xml", 1)
            .file("proj-g/build.gradle.kts", 1)
            .file("proj-g/src/main/kotlin/App.kt", 1)
            .file("proj-g/build/classes/kotlin/main/App.class", 40)
            .file("proj-g/.gradle/8.10/fileHashes/x.bin", 50)
            .file("proj-m/pom.xml", 1)
            .file("proj-m/src/main/java/App.java", 1)
            .file("proj-m/target/classes/App.class", 60)
    }

    #[test]
    fn gradle_and_maven_caches_and_build_output_are_each_one_plannable_item() {
        let items = scan(&jvm_home(), REGISTRY);
        assert_eq!(
            by_path(&items),
            [
                ("/home/ana/.gradle/caches".into(), "gradle-cache"),
                ("/home/ana/.gradle/wrapper/dists".into(), "gradle-cache"),
                ("/home/ana/.m2/repository".into(), "maven-repository"),
                ("/home/ana/proj-g/.gradle".into(), "gradle-project-cache"),
                ("/home/ana/proj-g/build".into(), "gradle-build"),
                ("/home/ana/proj-m/target".into(), "maven-target"),
            ]
        );
        for item in &items {
            let cache = [gradle::CACHE.id, maven::REPOSITORY.id].contains(&item.detector);
            let category = if cache {
                Category::PackageCaches
            } else {
                Category::BuildArtifacts
            };
            assert_eq!(item.category, category, "{}", item.path.display());
            assert_eq!(item.safety, Safety::Regenerates, "{}", item.path.display());
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: item.path.clone()
                }
            );
        }
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    #[test]
    fn a_target_beside_a_pom_is_maven_s_and_a_cargo_target_stays_cargo_s() {
        let tag = cargo_tag();
        let tree = Tree::new(HOME)
            .file("java/pom.xml", 1)
            .file("java/target/classes/App.class", 10)
            .file("rust/Cargo.toml", 1)
            .file_with("rust/target/CACHEDIR.TAG", &tag)
            .file("rust/target/debug/app", 20)
            .file("both/pom.xml", 1)
            .file("both/Cargo.toml", 1)
            .file_with("both/target/CACHEDIR.TAG", &tag)
            .file("both/target/debug/app", 30)
            .file("tagged/pom.xml", 1)
            .file_with("tagged/target/CACHEDIR.TAG", &tag)
            .file("tagged/target/debug/app", 40);
        assert_eq!(
            by_path(&scan(&tree, REGISTRY)),
            [
                ("/home/ana/both/target".into(), cargo_target::DETECTOR.id),
                ("/home/ana/java/target".into(), maven::TARGET.id),
                ("/home/ana/rust/target".into(), cargo_target::DETECTOR.id),
                ("/home/ana/tagged/target".into(), cargo_target::DETECTOR.id),
            ]
        );
    }

    #[test]
    fn the_gradle_user_home_is_never_claimed_whole_beside_a_home_build_script() {
        let tree = Tree::new(HOME)
            .file("build.gradle", 1)
            .file(".gradle/caches/modules-2/x.jar", 10)
            .file(".gradle/wrapper/dists/gradle-8.10-bin/x.zip", 20)
            .file(".gradle/gradle.properties", 1)
            .file(".gradle/init.d/mirror.gradle", 1);
        assert_eq!(
            by_path(&scan(&tree, REGISTRY)),
            [
                ("/home/ana/.gradle/caches".into(), "gradle-cache"),
                ("/home/ana/.gradle/wrapper/dists".into(), "gradle-cache"),
            ]
        );
    }

    #[test]
    fn gradle_and_maven_build_output_is_grouped_by_its_repository() {
        let repo = |rel: &str| ProjectContext {
            repo_root: Some(Path::new(HOME).join(rel)),
            ..ProjectContext::default()
        };
        let tree = jvm_home()
            .project("proj-g", repo("proj-g"))
            .project("proj-m", repo("proj-m"));
        let items = scan(&tree, REGISTRY);
        for (path, rel) in [
            ("/home/ana/proj-g/build", "proj-g"),
            ("/home/ana/proj-g/.gradle", "proj-g"),
            ("/home/ana/proj-m/target", "proj-m"),
        ] {
            let item = item_of(&items, path);
            assert_eq!(item.project, ProjectGroup::of(&repo(rel)), "{path}");
            assert!(item.project.is_some(), "{path}");
            assert!(item.owner.is_some(), "{path}");
        }
        let cache = item_of(&items, "/home/ana/.gradle/caches");
        assert_eq!(cache.project, None);
        assert_eq!(cache.owner, None);
    }

    /// The host a probe gives: `command` on `PATH`, having reported the
    /// tool path parsed from `stdout` under `key`.
    fn probed_host(command: &str, key: &str, path: Option<PathBuf>) -> HostContext {
        HostContext {
            commands: BTreeSet::from([command.to_string()]),
            tool_paths: path
                .map(|p| BTreeMap::from([(key.to_string(), p)]))
                .unwrap_or_default(),
            ..HostContext::default()
        }
    }

    // Hand-written `dotnet nuget locals global-packages --list` and
    // `ccache -k cache_dir` stdout.
    const NUGET_LOCALS: &str =
        include_str!("../adapters/fixtures/nuget-locals-global-packages.txt");
    const CCACHE_K_CACHE_DIR: &str = include_str!("../adapters/fixtures/ccache-k-cache-dir.txt");

    /// A home holding the NuGet packages folder and four .NET-looking
    /// projects, one of them without a project file.
    fn dotnet_home() -> Tree {
        Tree::new(HOME)
            .file(".nuget/packages/newtonsoft.json/13.0.3/x.nupkg", 10)
            .file("app/App.csproj", 1)
            .file("app/Program.cs", 1)
            .file("app/bin/Debug/net8.0/app.dll", 20)
            .file("app/obj/project.assets.json", 30)
            .file("lib/Lib.fsproj", 1)
            .file("lib/bin/x", 40)
            .file("vb/V.vbproj", 1)
            .file("vb/obj/x", 50)
            .file("nope/bin/x", 60)
    }

    #[test]
    fn dotnet_packages_and_project_output_are_each_one_plannable_item() {
        let items = scan(&dotnet_home(), REGISTRY);
        assert_eq!(
            by_path(&items),
            [
                ("/home/ana/.nuget/packages".into(), dotnet::NUGET.id),
                ("/home/ana/app/bin".into(), dotnet::BIN.id),
                ("/home/ana/app/obj".into(), dotnet::OBJ.id),
                ("/home/ana/lib/bin".into(), dotnet::BIN.id),
                ("/home/ana/vb/obj".into(), dotnet::OBJ.id),
            ]
        );
        assert_eq!(item_of(&items, "/home/ana/app/bin").size_bytes, 20);
        for item in &items {
            let category = if item.detector == dotnet::NUGET.id {
                Category::PackageCaches
            } else {
                Category::BuildArtifacts
            };
            assert_eq!(item.category, category, "{}", item.path.display());
            assert_eq!(item.safety, Safety::Regenerates, "{}", item.path.display());
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: item.path.clone()
                }
            );
        }
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    /// A home holding RubyGems' user gems, a Rails project, a Composer
    /// project and a Flutter app, plus what lies beside them and must not be
    /// claimed: the RubyGems credentials and specs, and hand-vendored code.
    fn ruby_php_dart_home() -> Tree {
        Tree::new(HOME)
            .file(".gem/ruby/3.3.0/gems/x/x.rb", 10)
            .file(".gem/credentials", 1)
            .file(".gem/specs/rubygems.org/x", 1)
            .file(".local/share/gem/ruby/3.2.0/gems/y/y.rb", 20)
            .file("rails/Gemfile.lock", 1)
            .file("rails/vendor/bundle/ruby/3.3.0/gems/z.rb", 30)
            .file("rails/vendor/javascript/hand.js", 1)
            .file(".cache/composer/files/x.zip", 40)
            .file("php/composer.lock", 1)
            .file("php/vendor/autoload.php", 50)
            .file(".pub-cache/hosted/pub.dev/x/x.dart", 60)
            .file("app/pubspec.yaml", 1)
            .file("app/.dart_tool/package_config.json", 70)
            .file("app/build/app.bin", 80)
    }

    #[test]
    fn ruby_php_and_dart_caches_and_project_output_are_each_one_plannable_item() {
        let items = scan(&ruby_php_dart_home(), REGISTRY);
        assert_eq!(
            by_path(&items),
            [
                ("/home/ana/.cache/composer".into(), "composer-cache"),
                ("/home/ana/.gem/ruby/3.3.0".into(), "ruby-gems"),
                ("/home/ana/.local/share/gem/ruby/3.2.0".into(), "ruby-gems"),
                ("/home/ana/.pub-cache".into(), "pub-cache"),
                ("/home/ana/app/.dart_tool".into(), "dart-tool"),
                ("/home/ana/app/build".into(), "dart-build"),
                ("/home/ana/php/vendor".into(), "composer-vendor"),
                ("/home/ana/rails/vendor/bundle".into(), "bundler-vendor"),
            ]
        );
        for item in &items {
            let path = item.path.display();
            let cache =
                [ruby::GEMS.id, composer::CACHE.id, dart::PUB_CACHE.id].contains(&item.detector);
            let category = if cache {
                Category::PackageCaches
            } else {
                Category::BuildArtifacts
            };
            assert_eq!(item.category, category, "{path}");
            let safety = if item.detector == ruby::GEMS.id {
                Safety::YourCall
            } else {
                Safety::Regenerates
            };
            assert_eq!(item.safety, safety, "{path}");
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: item.path.clone()
                },
                "{path}"
            );
        }
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    /// The path of every Item that holds `path`, the path itself included.
    fn holders_of<'a>(items: &'a [Item], path: &str) -> Vec<&'a Path> {
        items
            .iter()
            .filter(|item| Path::new(path).starts_with(&item.path))
            .map(|item| item.path.as_path())
            .collect()
    }

    /// A home holding Zig's global cache, a project with `.zig-cache/` and
    /// `zig-out/`, an old project with the legacy `zig-cache/`, and output
    /// beside no `build.zig` or beside a symlinked one, which must not be
    /// claimed.
    fn zig_home() -> Tree {
        Tree::new(HOME)
            .file(".cache/zig/p/pkg/x", 10)
            .file("proj/build.zig", 1)
            .file("proj/.zig-cache/o/x", 20)
            .file("proj/zig-out/bin/app", 30)
            .file("old/build.zig", 1)
            .file("old/zig-cache/x", 40)
            .file("nozig/zig-out/x", 50)
            .symlink("sym/build.zig", "../proj/build.zig")
            .file("sym/.zig-cache/x", 60)
    }

    #[test]
    fn zig_cache_and_project_output_are_each_one_plannable_item() {
        let items = scan(&zig_home(), REGISTRY);
        assert_eq!(
            by_path(&items),
            [
                ("/home/ana/.cache/zig".into(), zig::GLOBAL_CACHE.id),
                ("/home/ana/old/zig-cache".into(), zig::ZIG_CACHE_LEGACY.id),
                ("/home/ana/proj/.zig-cache".into(), zig::ZIG_CACHE.id),
                ("/home/ana/proj/zig-out".into(), zig::ZIG_OUT.id),
            ]
        );
        for (path, size) in [
            ("/home/ana/.cache/zig", 10),
            ("/home/ana/proj/.zig-cache", 20),
            ("/home/ana/proj/zig-out", 30),
            ("/home/ana/old/zig-cache", 40),
        ] {
            assert_eq!(item_of(&items, path).size_bytes, size, "{path}");
        }
        for item in &items {
            let path = item.path.display();
            let category = if item.detector == zig::GLOBAL_CACHE.id {
                Category::PackageCaches
            } else {
                Category::BuildArtifacts
            };
            assert_eq!(item.category, category, "{path}");
            assert_eq!(item.safety, Safety::Regenerates, "{path}");
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: item.path.clone()
                },
                "{path}"
            );
        }
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    /// A home holding a Stack project, two Cabal projects, Stack's and
    /// Cabal's caches, and what must not be claimed: a `dist-newstyle/`
    /// beside no marker, one directly in home beside a stray `*.cabal`, and
    /// Stack's own config.
    fn haskell_home() -> Tree {
        Tree::new(HOME)
            .file("st/stack.yaml", 1)
            .file("st/.stack-work/x", 10)
            .file("cb/foo.cabal", 1)
            .file("cb/dist-newstyle/x", 20)
            .file("cp/cabal.project", 1)
            .file("cp/dist-newstyle/x", 30)
            .file("bare/dist-newstyle/x", 40)
            .file("stray.cabal", 1)
            .file("dist-newstyle/x", 45)
            .file(".stack/programs/x86_64-linux/ghc-9.6.6/bin/ghc", 50)
            .file(".stack/programs/x86_64-linux/ghc-9.6.6.installed", 1)
            .file(".stack/snapshots/x", 60)
            .file(".stack/indices/x", 70)
            .file(".stack/config.yaml", 1)
            .file(".stack/global-project/stack.yaml", 1)
            .file(".cabal/store/ghc-9.6/x", 80)
            .file(".cabal/config", 1)
            .file(".local/state/cabal/store/ghc-9.6/x", 90)
    }

    #[test]
    fn haskell_caches_and_project_output_are_each_one_plannable_item() {
        let items = scan(&haskell_home(), REGISTRY);
        assert_eq!(
            by_path(&items),
            [
                ("/home/ana/.cabal/store".into(), haskell::CABAL_STORE.id),
                (
                    "/home/ana/.local/state/cabal/store".into(),
                    haskell::CABAL_STORE.id
                ),
                ("/home/ana/.stack/indices".into(), haskell::STACK_CACHE.id),
                (
                    "/home/ana/.stack/programs".into(),
                    haskell::STACK_PROGRAMS.id
                ),
                ("/home/ana/.stack/snapshots".into(), haskell::STACK_CACHE.id),
                (
                    "/home/ana/cb/dist-newstyle".into(),
                    haskell::DIST_NEWSTYLE.id
                ),
                (
                    "/home/ana/cp/dist-newstyle".into(),
                    haskell::DIST_NEWSTYLE.id
                ),
                ("/home/ana/st/.stack-work".into(), haskell::STACK_WORK.id),
            ]
        );
        for path in [
            "/home/ana/.stack/config.yaml",
            "/home/ana/.stack/global-project/stack.yaml",
            "/home/ana/.cabal/config",
        ] {
            assert!(holders_of(&items, path).is_empty(), "{path}");
        }
        assert_eq!(item_of(&items, "/home/ana/.stack/programs").size_bytes, 51);
        for item in &items {
            let path = item.path.display();
            let project = [haskell::STACK_WORK.id, haskell::DIST_NEWSTYLE.id];
            let category = if project.contains(&item.detector) {
                Category::BuildArtifacts
            } else {
                Category::PackageCaches
            };
            assert_eq!(item.category, category, "{path}");
            if item.detector == haskell::STACK_PROGRAMS.id {
                assert_eq!(item.safety, Safety::YourCall, "{path}");
                assert!(!preselected(item, NOW, &Settings::default()), "{path}");
            } else {
                assert_eq!(item.safety, Safety::Regenerates, "{path}");
            }
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: item.path.clone()
                },
                "{path}"
            );
        }
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    /// A home holding Hex's and Mix's caches, a Mix project, and what must
    /// not be claimed: Hex's config and a `deps/` beside a `package.json`.
    fn elixir_home() -> Tree {
        Tree::new(HOME)
            .file("app/mix.exs", 1)
            .file("app/_build/dev/lib/x", 10)
            .file("app/deps/jason/x", 20)
            .file("js/package.json", 1)
            .file("js/deps/x", 30)
            .file(".hex/packages/hexpm/x", 40)
            .file(".hex/hex.config", 1)
            .file(".mix/archives/x", 50)
    }

    #[test]
    fn elixir_caches_and_project_output_are_each_one_plannable_item() {
        let items = scan(&elixir_home(), REGISTRY);
        assert_eq!(
            by_path(&items),
            [
                ("/home/ana/.hex/packages".into(), elixir::HEX.id),
                ("/home/ana/.mix".into(), elixir::MIX.id),
                ("/home/ana/app/_build".into(), elixir::BUILD.id),
                ("/home/ana/app/deps".into(), elixir::DEPS.id),
            ]
        );
        assert!(holders_of(&items, "/home/ana/.hex/hex.config").is_empty());
        assert_eq!(item_of(&items, "/home/ana/app/deps").size_bytes, 20);
        for item in &items {
            let path = item.path.display();
            let cache = [elixir::HEX.id, elixir::MIX.id].contains(&item.detector);
            let category = if cache {
                Category::PackageCaches
            } else {
                Category::BuildArtifacts
            };
            assert_eq!(item.category, category, "{path}");
            assert_eq!(item.safety, Safety::Regenerates, "{path}");
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: item.path.clone()
                },
                "{path}"
            );
        }
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    #[test]
    fn the_nuget_folder_the_probe_reported_is_cleaned_by_dotnet_and_plannable() {
        let reported = crate::adapters::nuget_locals::global_packages(NUGET_LOCALS);
        let host = probed_host("dotnet", NUGET_PACKAGES, reported);
        let items =
            dotnet_home().scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
        let nuget = item_of(&items, "/home/ana/.nuget/packages");
        assert_eq!(
            nuget.clean.display(),
            "dotnet nuget locals global-packages --clear  # /home/ana/.nuget/packages"
        );
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    #[test]
    fn an_out_of_source_cmake_build_is_one_item_removed_whole() {
        let tree = Tree::new(HOME)
            .file("proj/CMakeLists.txt", 1)
            .file("proj/src/main.c", 1)
            .file("proj/build/CMakeCache.txt", 2)
            .file("proj/build/CMakeFiles/app.dir/main.o", 30)
            .file("proj/build/app", 40);
        let items = scan(&tree, REGISTRY);
        assert_eq!(
            by_path(&items),
            [("/home/ana/proj/build".into(), cpp::CMAKE_BUILD.id)]
        );
        let build = &items[0];
        assert_eq!(build.size_bytes, 72);
        assert_eq!(build.category, Category::BuildArtifacts);
        assert_eq!(build.safety, Safety::Regenerates);
        assert_eq!(
            build.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/ana/proj/build")
            }
        );
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    #[test]
    fn an_in_source_cmake_build_offers_only_cmake_s_files_as_the_user_s_call() {
        let tree = Tree::new(HOME)
            .file("src/CMakeLists.txt", 1)
            .file("src/main.c", 1)
            .file("src/Makefile", 1)
            .file("src/CMakeCache.txt", 2)
            .file("src/CMakeFiles/app.dir/main.o", 30);
        let items = scan(&tree, REGISTRY);
        assert_eq!(
            by_path(&items),
            [("/home/ana/src/CMakeFiles".into(), cpp::CMAKE_IN_SOURCE.id)]
        );
        let files = &items[0];
        assert_eq!(files.safety, Safety::YourCall);
        assert!(!preselected(files, 1_800_000_000, &Settings::default()));
        assert_eq!(
            files.clean.commands(),
            vec![[
                "rm",
                "-rf",
                "--one-file-system",
                "--",
                "/home/ana/src/CMakeFiles",
                "/home/ana/src/CMakeCache.txt",
            ]
            .map(String::from)
            .to_vec()]
        );
        assert!(!Path::new("/home/ana/src").starts_with(&files.path));
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }

    fn ccache_home() -> Tree {
        Tree::new(HOME)
            .file_with(".cache/ccache/CACHEDIR.TAG", &tag())
            .file(".cache/ccache/a/b/x", 10)
            .file(".cache/ccache/ccache.conf", 1)
    }

    #[test]
    fn the_ccache_cache_beats_its_own_tag_and_is_cleaned_by_what_the_host_reported() {
        let reported = crate::adapters::ccache::cache_dir(CCACHE_K_CACHE_DIR);
        let cases = [
            (
                probed_host("ccache", CCACHE_DIR, reported),
                "ccache -C  # /home/ana/.cache/ccache",
            ),
            (
                probed_host("ccache", CCACHE_DIR, None),
                "rm -rf --one-file-system -- /home/ana/.cache/ccache",
            ),
        ];
        for (host, shown) in cases {
            let items =
                ccache_home().scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
            assert_eq!(
                by_path(&items),
                [("/home/ana/.cache/ccache".into(), cpp::CCACHE.id)]
            );
            assert_eq!(items[0].category, Category::PackageCaches);
            assert_eq!(items[0].safety, Safety::Regenerates);
            assert_eq!(items[0].clean.display(), shown);
            let rest = remainder(
                Path::new(HOME),
                &ccache_home().cache_entries(".cache"),
                &items,
            );
            assert!(rest.is_empty(), "{rest:?}");
            let plan = plans_all(items);
            assert!(plan.is_ok(), "{:?}", plan.err());
        }
    }

    #[test]
    fn a_vendor_dir_without_a_regular_lockfile_beside_it_is_never_claimed() {
        let tree = Tree::new(HOME)
            .file("lib/vendor/autoload.php", 10)
            .file("lib/vendor/bundle/ruby/3.3.0/gems/z.rb", 20)
            .file("gomod/go.mod", 1)
            .file("gomod/vendor/example.com/x/x.go", 30)
            .dir("fake/composer.lock")
            .file("fake/vendor/autoload.php", 40)
            .dir("fake/Gemfile.lock")
            .file("fake/vendor/bundle/ruby/3.3.0/gems/z.rb", 50)
            .symlink("linked/composer.lock", "../php/composer.lock")
            .symlink("linked/Gemfile.lock", "../rails/Gemfile.lock")
            .file("linked/vendor/bundle/ruby/3.3.0/gems/z.rb", 60);
        let items = scan(&tree, REGISTRY);
        assert!(
            !items
                .iter()
                .any(|item| item.path.ends_with("vendor") || item.path.ends_with("vendor/bundle")),
            "{:?}",
            by_path(&items)
        );
    }

    #[test]
    fn a_vendor_dir_beside_both_lockfiles_leaves_all_but_bundle_alone() {
        let tree = Tree::new(HOME)
            .file("app/composer.lock", 1)
            .file("app/Gemfile.lock", 1)
            .file("app/vendor/autoload.php", 10)
            .file("app/vendor/javascript/hand.js", 1)
            .file("app/vendor/bundle/ruby/3.3.0/gems/z.rb", 20);
        assert_eq!(
            by_path(&scan(&tree, REGISTRY)),
            [("/home/ana/app/vendor/bundle".into(), ruby::BUNDLE.id)]
        );
    }

    #[test]
    fn user_gems_are_the_users_call_and_the_gem_home_is_never_claimed() {
        let items = scan(&ruby_php_dart_home(), REGISTRY);
        let gems: Vec<_> = items
            .iter()
            .filter(|item| item.detector == ruby::GEMS.id)
            .collect();
        assert_eq!(gems.len(), 2, "{:?}", by_path(&items));
        for item in gems {
            assert_eq!(item.safety, Safety::YourCall);
            assert!(!preselected(item, NOW, &Settings::default()));
        }
        for kept in [
            "/home/ana/.gem",
            "/home/ana/.gem/credentials",
            "/home/ana/.gem/specs",
            "/home/ana/.local/share/gem",
        ] {
            assert!(
                !items
                    .iter()
                    .any(|item| Path::new(kept).starts_with(&item.path)),
                "{kept} is claimed: {:?}",
                by_path(&items)
            );
        }
    }

    #[test]
    fn ruby_php_and_dart_caches_clean_through_their_tool_at_a_reported_path() {
        const GEMS: &str = "/home/ana/.local/share/gem/ruby/3.2.0";
        let host = HostContext {
            commands: ["gem", "composer", "dart"].map(String::from).into(),
            tool_paths: BTreeMap::from([
                (GEM_USER_DIR.to_string(), PathBuf::from(GEMS)),
                (
                    COMPOSER_CACHE.to_string(),
                    PathBuf::from("/home/ana/.cache/composer"),
                ),
                (PUB_CACHE.to_string(), PathBuf::from("/home/ana/.pub-cache")),
            ]),
            ..HostContext::default()
        };
        let items =
            ruby_php_dart_home().scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), &host);
        let tool = |argv: &[&str], path: &str| CleanMethod::ToolCommandAt {
            argv: argv.iter().map(|a| a.to_string()).collect(),
            path: PathBuf::from(path),
        };
        for (path, clean) in [
            (GEMS, tool(&["gem", "cleanup", "--user-install"], GEMS)),
            (
                "/home/ana/.cache/composer",
                tool(&["composer", "clear-cache"], "/home/ana/.cache/composer"),
            ),
            (
                "/home/ana/.pub-cache",
                tool(
                    &["dart", "pub", "cache", "clean", "-f"],
                    "/home/ana/.pub-cache",
                ),
            ),
            // Another Ruby's ABI dir was not the one gem reported.
            (
                "/home/ana/.gem/ruby/3.3.0",
                CleanMethod::RemoveTree {
                    path: PathBuf::from("/home/ana/.gem/ruby/3.3.0"),
                },
            ),
        ] {
            assert_eq!(item_of(&items, path).clean, clean, "{path}");
        }
        let plan = plans_all(items);
        assert!(plan.is_ok(), "{:?}", plan.err());
    }
}
