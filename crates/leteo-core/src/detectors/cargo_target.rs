//! A Rust project's build output: the `target/` directory cargo writes beside
//! a `Cargo.toml`, recognised by the `CACHEDIR.TAG` cargo writes into it.
//!
//! cargo rebuilds all of it on the next build, so it regenerates. When the
//! manifest is still there and the host has `cargo`, `cargo clean` removes it
//! the way cargo expects;
//! when it is gone, nothing owns the directory any more and it is removed as
//! one tree.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{
    remove_tree, Candidate, Detector, Signature, StalenessSignal, CACHEDIR_TAG,
    CARGO_PROFILE_SUBDIRS, CARGO_TAG_TEXT, RUSTC_INFO,
};
use crate::domain::{
    cargo_build_dir_config, Category, CleanMethod, Item, OwnerKind, RecurrenceTip, Safety,
};

/// The manifest whose presence beside `target/` names its owner.
const MANIFEST: &str = "Cargo.toml";

/// How to stop each checkout building its own copy of every dependency. Copy
/// only: nothing writes shell config (D21). `$HOME` rather than `~`, which
/// fish leaves literal after `=` (D95).
const TIP: RecurrenceTip = RecurrenceTip {
    text: "Every checkout of this repo builds its own target/. A shared target dir builds each dependency once.",
    snippet: r#"export CARGO_TARGET_DIR="$HOME/.cache/cargo-target""#,
};

/// Claims a directory named `target` holding the `CACHEDIR.TAG` cargo writes,
/// whether or not a `Cargo.toml` sits beside it; one without the tag is not
/// claimed, since `cargo clean --target-dir` refuses it (D92). The
/// `Cargo.toml` beside it decides how it is cleaned and whether it is an
/// orphan.
///
/// Its staleness is the newest of `.rustc_info.json`, the child directories
/// and the `deps/`, `.fingerprint/` and `incremental/` inside each, read from
/// `target/` alone: `cargo check`, `test` and rust-analyzer write only into
/// those, and a profile dir's own mtime changes only when a direct entry does
/// (D94).
pub const DETECTOR: Detector = Detector {
    id: "cargo-target",
    label: "Rust build output",
    signature: Signature::NamedTag {
        dir_name: "target",
        tag_text: CARGO_TAG_TEXT,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::NewestMtime {
        files: &[RUSTC_INFO],
        child_dirs: true,
        nested_dirs: CARGO_PROFILE_SUBDIRS,
    },
    files_of_interest: &[RUSTC_INFO],
    files_to_read: &[CACHEDIR_TAG],
    recurrence_tip: Some(TIP),
    clean: cargo_clean,
    orphaned: manifest_gone,
    note: None,
};

/// `cargo clean --manifest-path <parent>/Cargo.toml --target-dir <path>
/// --config build.build-dir="<path>"` when the host has `cargo` and the parent
/// holds a `Cargo.toml` regular file. Otherwise the directory is removed as
/// one tree.
///
/// `cargo clean` also removes cargo's `build.build-dir`, which `--target-dir`
/// does not override, so it is pinned to the same path: cargo removes exactly
/// the claimed directory and nothing a config or the environment could
/// redirect it to (D93).
fn cargo_clean(c: &Candidate<'_>) -> CleanMethod {
    let path = &c.dir.path;
    match path.parent() {
        Some(parent)
            if c.host.has_command("cargo") && c.parent.is_some_and(|p| p.has_file(MANIFEST)) =>
        {
            let target = path.to_string_lossy().into_owned();
            CleanMethod::ToolCommand {
                argv: vec![
                    "cargo".into(),
                    "clean".into(),
                    "--manifest-path".into(),
                    parent.join(MANIFEST).to_string_lossy().into_owned(),
                    "--target-dir".into(),
                    target.clone(),
                    "--config".into(),
                    cargo_build_dir_config(&target),
                ],
            }
        }
        _ => remove_tree(c),
    }
}

/// Whether the `Cargo.toml` beside it is gone and no cargo config names it as
/// a shared target dir.
fn manifest_gone(c: &Candidate<'_>) -> bool {
    !c.parent.is_some_and(|p| p.has_file(MANIFEST))
        && !c.host.cargo_target_dirs.contains(&c.dir.path)
}

/// Keeps the recurrence tip only where it applies (Decision 8): on a
/// `cargo-target` Item whose [`group`](crate::domain::Owner::group) holds at
/// least two `cargo-target` Items, one of them in a worktree or an agent
/// checkout. Every other `cargo-target` Item loses it, including one with no
/// owner or no group. Items of other detectors are left alone.
///
/// The engine runs it once over a Scan's Items, after the walk.
pub fn scope_recurrence_tip(items: &mut [Item]) {
    let mut groups: BTreeMap<PathBuf, (usize, bool)> = BTreeMap::new();
    for (group, kind) in items.iter().filter_map(group_of) {
        let (count, linked) = groups.entry(group.to_path_buf()).or_default();
        *count += 1;
        *linked |= matches!(kind, OwnerKind::Worktree | OwnerKind::AgentCheckout);
    }
    for item in items.iter_mut().filter(|i| i.detector == DETECTOR.id) {
        let keep = group_of(item)
            .and_then(|(group, _)| groups.get(group))
            .is_some_and(|&(count, linked)| count >= 2 && linked);
        if !keep {
            item.recurrence_tip = None;
        }
    }
}

/// The group and owner kind of a `cargo-target` Item that has both.
fn group_of(item: &Item) -> Option<(&Path, OwnerKind)> {
    let owner = item
        .owner
        .as_ref()
        .filter(|_| item.detector == DETECTOR.id)?;
    Some((owner.group.as_deref()?, owner.kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::item_beside;
    use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, Owner, Staleness};
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/proj/target";

    fn target() -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(PATH),
            ..DirEvidence::default()
        }
    }

    /// `/home/ana/proj`, holding `entries`.
    fn proj(entries: &[(&str, EntryKind)]) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from("/home/ana/proj"),
            entries: entries
                .iter()
                .map(|&(name, kind)| Entry {
                    name: name.into(),
                    kind,
                })
                .collect(),
            ..DirEvidence::default()
        }
    }

    fn with_manifest() -> DirEvidence {
        proj(&[(MANIFEST, EntryKind::File)])
    }

    fn listing(paths: &[&str]) -> HostContext {
        HostContext {
            cargo_target_dirs: paths.iter().map(PathBuf::from).collect(),
            ..HostContext::default()
        }
    }

    fn with_cargo() -> HostContext {
        HostContext {
            commands: ["cargo".to_string()].into(),
            ..HostContext::default()
        }
    }

    #[test]
    fn without_cargo_it_removes_the_tree_even_beside_a_manifest() {
        let parent = with_manifest();
        let item = item_beside(&DETECTOR, &target(), &parent, &HostContext::default(), 1);
        let path = PathBuf::from(PATH);
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
        assert!(!item.orphaned);
    }

    #[test]
    fn beside_a_manifest_it_runs_exactly_cargo_clean_on_its_own_path() {
        let parent = with_manifest();
        let item = item_beside(&DETECTOR, &target(), &parent, &with_cargo(), 1);
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: [
                    "cargo",
                    "clean",
                    "--manifest-path",
                    "/home/ana/proj/Cargo.toml",
                    "--target-dir",
                    PATH,
                    "--config",
                    "build.build-dir=\"/home/ana/proj/target\"",
                ]
                .map(String::from)
                .to_vec()
            }
        );
    }

    #[test]
    fn staleness_counts_every_child_dir_and_the_profile_subdirs_inside_each() {
        let parent = with_manifest();
        let staleness_of = |dirs: &[(&str, i64)], nested: &[(&str, i64)]| {
            let dir = DirEvidence {
                mtimes: BTreeMap::from([(RUSTC_INFO.into(), 100)]),
                dir_mtimes: dirs.iter().map(|&(n, at)| (n.into(), at)).collect(),
                nested_dir_mtimes: nested.iter().map(|&(k, at)| (k.into(), at)).collect(),
                ..target()
            };
            item_beside(&DETECTOR, &dir, &parent, &HostContext::default(), 1).staleness
        };
        let at = |file: &str, at| Staleness::EvidenceMtime {
            file: file.into(),
            at,
        };

        let doc = staleness_of(&[("debug", 200), ("doc", 400)], &[("debug/deps", 300)]);
        assert_eq!(doc, at("doc", 400));

        for sub in CARGO_PROFILE_SUBDIRS {
            let key = format!("debug/{sub}");
            let used = staleness_of(&[("debug", 200), ("doc", 250)], &[(key.as_str(), 300)]);
            assert_eq!(used, at(&key, 300));
        }

        let build = staleness_of(&[("debug", 200)], &[("debug/build", 300)]);
        assert_eq!(build, at("debug", 200));
    }

    #[test]
    fn without_a_manifest_it_removes_the_tree() {
        let path = PathBuf::from(PATH);
        let host = with_cargo();
        for parent in [
            proj(&[]),
            proj(&[(MANIFEST, EntryKind::Symlink)]),
            proj(&[(MANIFEST, EntryKind::Dir)]),
        ] {
            let item = item_beside(&DETECTOR, &target(), &parent, &host, 1);
            assert_eq!(item.clean, CleanMethod::RemoveTree { path: path.clone() });
            assert_eq!(
                item.clean.display(),
                format!("rm -rf --one-file-system -- {PATH}")
            );
        }
    }

    #[test]
    fn a_path_without_a_parent_removes_the_tree() {
        let root = DirEvidence {
            path: PathBuf::from("/"),
            ..DirEvidence::default()
        };
        let parent = with_manifest();
        let item = item_beside(&DETECTOR, &root, &parent, &HostContext::default(), 1);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/")
            }
        );
    }

    #[test]
    fn it_is_orphaned_only_without_a_manifest_or_a_listing() {
        let orphaned = |parent: &DirEvidence, host: &HostContext| {
            item_beside(&DETECTOR, &target(), parent, host, 1).orphaned
        };
        let none = HostContext::default();
        assert!(orphaned(&proj(&[]), &none));
        assert!(orphaned(&proj(&[(MANIFEST, EntryKind::Symlink)]), &none));
        assert!(orphaned(&proj(&[]), &listing(&["/home/ana/other/target"])));
        assert!(!orphaned(&proj(&[]), &listing(&[PATH])));
        assert!(!orphaned(&with_manifest(), &none));
    }

    #[test]
    fn it_is_build_artifacts_regenerates_with_the_shared_dir_tip() {
        let item = item_beside(
            &DETECTOR,
            &target(),
            &with_manifest(),
            &HostContext::default(),
            1,
        );
        assert_eq!(item.detector, "cargo-target");
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::Regenerates);
        let tip = item.recurrence_tip.expect("cargo-target carries a tip");
        assert_eq!(
            tip.snippet,
            r#"export CARGO_TARGET_DIR="$HOME/.cache/cargo-target""#
        );
        assert!(tip.text.contains("target/"));
    }

    /// fish expands `~` only at the start of a token, so `VAR=~/…` would
    /// store a literal `~` and cargo would build into `./~/…` (D95).
    #[test]
    fn the_tip_snippet_names_home_without_a_tilde() {
        assert!(!TIP.snippet.contains('~'));
        assert!(TIP.snippet.contains("\"$HOME/"));
    }

    /// A `detector` Item at `path` owned by `kind` in `group`, carrying the
    /// tip as the walk leaves it.
    fn owned(detector: &'static str, path: &str, owner: Option<(OwnerKind, &str)>) -> Item {
        let dir = DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        };
        let mut item = item_beside(
            &DETECTOR,
            &dir,
            &with_manifest(),
            &HostContext::default(),
            1,
        );
        item.detector = detector;
        item.owner = owner.map(|(kind, group)| Owner {
            kind,
            group: Some(PathBuf::from(group)),
            worktree: None,
        });
        item
    }

    fn tips_after_scoping(mut items: Vec<Item>) -> Vec<bool> {
        scope_recurrence_tip(&mut items);
        items.iter().map(|i| i.recurrence_tip.is_some()).collect()
    }

    const ID: &str = DETECTOR.id;

    #[test]
    fn a_lone_repo_loses_the_tip() {
        let items = vec![owned(ID, "/r/target", Some((OwnerKind::Repo, "/r")))];
        assert_eq!(tips_after_scoping(items), [false]);
    }

    #[test]
    fn a_repo_and_its_worktree_keep_the_tip() {
        let items = vec![
            owned(ID, "/r/target", Some((OwnerKind::Repo, "/r"))),
            owned(ID, "/wt/target", Some((OwnerKind::Worktree, "/r"))),
        ];
        assert_eq!(tips_after_scoping(items), [true, true]);
    }

    #[test]
    fn two_repos_in_different_groups_lose_the_tip() {
        let items = vec![
            owned(ID, "/a/target", Some((OwnerKind::Repo, "/a"))),
            owned(ID, "/b/target", Some((OwnerKind::Repo, "/b"))),
        ];
        assert_eq!(tips_after_scoping(items), [false, false]);
    }

    #[test]
    fn two_repo_kind_items_in_one_group_lose_the_tip() {
        let items = vec![
            owned(ID, "/r/target", Some((OwnerKind::Repo, "/r"))),
            owned(ID, "/r/sub/target", Some((OwnerKind::Repo, "/r"))),
        ];
        assert_eq!(tips_after_scoping(items), [false, false]);
    }

    #[test]
    fn an_item_with_no_owner_or_no_group_loses_the_tip() {
        let mut groupless = owned(ID, "/a/x/target", Some((OwnerKind::AgentCheckout, "/r")));
        groupless.owner.as_mut().unwrap().group = None;
        let items = vec![
            owned(ID, "/r/target", Some((OwnerKind::Repo, "/r"))),
            owned(ID, "/wt/target", None),
            groupless,
        ];
        assert_eq!(tips_after_scoping(items), [false, false, false]);
    }

    #[test]
    fn an_agent_checkout_alone_in_its_group_loses_the_tip() {
        let items = vec![owned(
            ID,
            "/a/x/target",
            Some((OwnerKind::AgentCheckout, "/r")),
        )];
        assert_eq!(tips_after_scoping(items), [false]);
    }

    #[test]
    fn other_detectors_items_are_untouched() {
        let items = vec![
            owned("other", "/r/out", Some((OwnerKind::Repo, "/r"))),
            owned("other", "/x/out", None),
            owned(ID, "/r/target", Some((OwnerKind::Repo, "/r"))),
        ];
        assert_eq!(tips_after_scoping(items), [true, true, false]);
    }

    #[test]
    fn other_detectors_items_do_not_count_toward_a_group() {
        let items = vec![
            owned("other", "/wt/out", Some((OwnerKind::Worktree, "/r"))),
            owned(ID, "/r/target", Some((OwnerKind::Repo, "/r"))),
        ];
        assert_eq!(tips_after_scoping(items), [true, false]);
    }
}
