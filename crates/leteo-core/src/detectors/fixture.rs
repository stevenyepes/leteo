//! Test-only: an in-memory directory tree and a pure walk over it.
//!
//! The walk drives the detectors the way the scan engine in `src-tauri` will:
//! one [`DirEvidence`] per directory, [`visit_with`] against the parent's
//! evidence, and one [`Item`] per claimed subtree. It decides descent and
//! sizing only through [`visit_with`] and [`may_enter`], so its tests pin the
//! rule the engine shares. The tree is plain data, so no test here touches the
//! real filesystem, clock or environment.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::cache_remainder::CacheEntry;
use super::walk::{may_enter, visit_with, Visit};
use super::{union_over, Candidate, Claim, Detector};
use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, Item, ProjectContext};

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
    let project = ProjectContext::default();
    let claim = Claim {
        detector,
        candidate: Candidate {
            dir,
            parent: None,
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
            Self::Dir { dev } => *dev,
            Self::File { .. } | Self::Symlink => parent_dev,
        }
    }
}

/// A directory tree held in memory, keyed by path relative to `root`; the
/// empty path is the root itself, on [`ROOT_DEV`].
///
/// Built by chaining: declaring a path creates its missing ancestors as
/// directories, and a directory sits on its parent's device unless declared
/// with [`Tree::dir_on`].
#[derive(Debug)]
pub struct Tree {
    root: PathBuf,
    nodes: BTreeMap<PathBuf, Node>,
}

impl Tree {
    /// An empty tree rooted at `root`.
    pub fn new(root: &str) -> Self {
        Self {
            root: PathBuf::from(root),
            nodes: BTreeMap::from([(PathBuf::new(), Node::Dir { dev: ROOT_DEV })]),
        }
    }

    /// A directory on its parent's device.
    pub fn dir(mut self, rel: &str) -> Self {
        self.ensure_dir(Path::new(rel));
        self
    }

    /// A directory on device `dev`; what is declared beneath it inherits it.
    pub fn dir_on(self, rel: &str, dev: u64) -> Self {
        self.insert(rel, Node::Dir { dev })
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

    /// Sets the modification time, in Unix seconds, of a file declared
    /// earlier.
    pub fn mtime(mut self, rel: &str, at: i64) -> Self {
        match self.nodes.get_mut(Path::new(rel)) {
            Some(Node::File { mtime, .. }) => *mtime = Some(at),
            _ => panic!("{rel} is not a declared file"),
        }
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
    /// `files_to_read` and mtimes only for its `files_of_interest`. A claimed
    /// directory is sized as its whole subtree and nothing inside it is
    /// classified. The walk never follows a symlink, and never enters or sizes
    /// a directory on another device. Every directory has `project`.
    pub fn scan(
        &self,
        registry: &'static [Detector],
        project: &ProjectContext,
        home: &Path,
        host: &HostContext,
    ) -> Vec<Item> {
        self.scan_in(registry, &[("", project.clone())], home, host)
    }

    /// Walks the tree as [`Tree::scan`] does, with a ProjectContext per
    /// subtree: a directory has the one in `projects` whose relative path is
    /// its longest prefix, component by component, else none.
    pub fn scan_in(
        &self,
        registry: &'static [Detector],
        projects: &[(&str, ProjectContext)],
        home: &Path,
        host: &HostContext,
    ) -> Vec<Item> {
        let walk = Walk {
            tree: self,
            registry,
            projects,
            no_project: ProjectContext::default(),
            home,
            host,
            to_read: union_over(registry, |d| d.files_to_read),
            of_interest: union_over(registry, |d| d.files_of_interest),
        };
        let mut items = Vec::new();
        walk.visit(Path::new(""), None, &mut items);
        items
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
            Some(Node::Dir { dev }) => *dev,
            Some(_) => panic!("{} is not a directory", rel.display()),
            None => {
                let dev = self.ensure_dir(rel.parent().unwrap());
                self.nodes.insert(rel.to_path_buf(), Node::Dir { dev });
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
            Some(Node::Dir { dev }) => *dev,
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

/// One walk over a [`Tree`] with a fixed registry.
struct Walk<'a> {
    tree: &'a Tree,
    registry: &'static [Detector],
    projects: &'a [(&'a str, ProjectContext)],
    no_project: ProjectContext,
    home: &'a Path,
    host: &'a HostContext,
    to_read: BTreeSet<&'static str>,
    of_interest: BTreeSet<&'static str>,
}

impl Walk<'_> {
    fn visit(&self, rel: &Path, parent: Option<&DirEvidence>, items: &mut Vec<Item>) {
        let dir = self.evidence(rel);
        let candidate = Candidate {
            dir: &dir,
            parent,
            project: project_for(self.projects, rel).unwrap_or(&self.no_project),
            home: self.home,
            host: self.host,
        };
        match visit_with(self.registry, candidate) {
            Visit::Claimed(claim) => items.push(claim.item(self.tree.size_of(rel))),
            Visit::Descend => {
                for (child, node) in self.tree.children(rel) {
                    if self.tree.may_enter(rel, node) {
                        self.visit(child, Some(&dir), items);
                    }
                }
            }
        }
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
            if let Node::File { content, mtime, .. } = node {
                if let Some(text) = content.as_ref().filter(|_| self.to_read.contains(name)) {
                    ev.contents.insert(name.to_string(), text.clone());
                }
                if let Some(at) = mtime.filter(|_| self.of_interest.contains(name)) {
                    ev.mtimes.insert(name.to_string(), at);
                }
            }
        }
        ev
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::cache_remainder::{self, remainder, THRESHOLD_BYTES};
    use crate::detectors::{
        bun, cachedir_tag, chromium, firefox, jetbrains, node_modules, npm, pnpm, thumbnails,
        trash, vscode, yarn, Signature, StalenessSignal, CACHEDIR_TAG_SIGNATURE, REGISTRY,
    };
    use crate::domain::{
        preselected, Category, CleanMethod, ProjectGroup, Safety, Settings, Staleness, PNPM_STORE,
        YARN_CACHE,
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
            .file_with("proj/target/CACHEDIR.TAG", &tag())
            .file("proj/target/debug/app", 1000);
        assert_eq!(ids(&scan(&tree, REGISTRY)), ["cachedir-tag"]);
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
            let browser = [firefox::DETECTOR.id, chromium::DETECTOR.id].contains(&item.detector);
            assert_eq!(item.note.is_some(), browser, "{}", item.path.display());
        }
        let size = |id: &str| items.iter().find(|i| i.detector == id).unwrap().size_bytes;
        assert_eq!(size(thumbnails::DETECTOR.id), 100);
        assert_eq!(size(trash::DETECTOR.id), 250);
        assert_eq!(size(firefox::DETECTOR.id), 600);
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
    fn the_bun_cache_is_cleaned_by_bun() {
        let tree = Tree::new(HOME).file(".bun/install/cache/x", 10);
        let item = cache_item(&tree, &bun::DETECTOR, &host_with("bun"));
        assert_eq!(item.path, PathBuf::from("/home/ana/.bun/install/cache"));
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.clean.display(), "bun pm cache rm");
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
        let cases: [(&Detector, Tree, &str); 4] = [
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
}
