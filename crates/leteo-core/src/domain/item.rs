use std::path::PathBuf;

use super::{Category, CleanMethod, Owner, ProjectGroup, Safety, Staleness, Toolchain};

/// A hint for keeping a kind of space from growing back, with a snippet the
/// user can copy.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecurrenceTip {
    /// The hint, in plain words.
    pub text: &'static str,
    /// The config or command that applies it.
    pub snippet: &'static str,
}

/// What snapper says about one snapshot, shown in the Snapshots table.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotMeta {
    /// The snapper config it belongs to, such as `root`.
    pub config: String,
    /// Its number within that config.
    pub number: u32,
    /// `single`, `pre` or `post`, as snapper wrote it.
    pub kind: String,
    /// When it was taken: display text, local time as snapper wrote it.
    pub date: String,
    /// Its description, which may be empty.
    pub description: String,
    /// Its cleanup algorithm, empty for none.
    pub cleanup: String,
    /// The `pre` snapshot a `post` snapshot pairs with, if any.
    pub pre_number: Option<u32>,
}

/// The Steam game an Item is, shown in the games table.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamGame {
    /// Its Steam app id.
    pub appid: u32,
    /// Its name, as its app manifest gives it.
    pub name: String,
    /// The Steam library folder it is installed in.
    pub library: PathBuf,
}

/// What git says about the agent worktree an Item is, shown before the user
/// agrees to remove it, and compared with what git says just before the
/// removal.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentWorktree {
    /// The main repository it is a worktree of.
    pub main: PathBuf,
    /// The branch it has checked out, which its removal keeps; `None` for a
    /// detached HEAD, or when git could not say.
    pub branch: Option<String>,
    /// How many of its commits no remote-tracking branch holds; `None` when
    /// git could not say.
    pub unpushed: Option<u64>,
    /// The ignored files and folders in it that are not known build output,
    /// relative to it, sorted. `git worktree remove` deletes them without a
    /// word, so the user is shown each one.
    pub ignored: Vec<String>,
}

/// One concrete path inside a Category, with its size and how it is removed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// The path this Item measures.
    pub path: PathBuf,
    /// The rail screen it is listed under.
    pub category: Category,
    /// Whether it may be pre-selected or is the user's call.
    pub safety: Safety,
    /// How it is removed; the Step shows exactly this.
    pub clean: CleanMethod,
    /// Its size on disk, in bytes.
    pub size_bytes: u64,
    /// When it was last put to use.
    pub staleness: Staleness,
    /// Whether whatever owned it is gone.
    pub orphaned: bool,
    /// The checkout it sits in, if any: what Items are grouped by.
    pub project: Option<ProjectGroup>,
    /// The id of the detector that found it.
    pub detector: &'static str,
    /// The detector's label: the finer kind within the Category.
    pub label: &'static str,
    /// How to keep this space from growing back, if there is a way.
    pub recurrence_tip: Option<RecurrenceTip>,
    /// A caution shown beside the Item, such as "Close Firefox first.", if
    /// its detector has one.
    pub note: Option<&'static str>,
    /// Who it belongs to, for grouping. Only Build artifacts Items have one,
    /// and only when the project tells it (see [`Owner::of`]).
    pub owner: Option<Owner>,
    /// Why this Item cannot be selected, shown in place of its toggle, such as a
    /// missing tool. `None` for an Item that may be selected. An unavailable Item
    /// is never pre-selected and a Plan refuses it.
    pub unavailable: Option<&'static str>,
    /// The installed toolchain version this Item is, if it is one: set only for
    /// a version directory under a toolchain manager's install tree.
    pub toolchain: Option<Toolchain>,
    /// The snapper snapshot this Item is, if it is one: set only for an Item
    /// of the Snapshots listing.
    pub snapshot: Option<SnapshotMeta>,
    /// The Steam game this Item is, if it is one: set only for an Item of the
    /// Steam games pass.
    pub game: Option<SteamGame>,
    /// The agent worktree this Item is, if it is one: set only by the
    /// agent worktrees pass.
    pub agent_worktree: Option<AgentWorktree>,
}

impl Item {
    /// Whether removing this Item runs as root, which makes its Step a Gate.
    /// Follows [`CleanMethod::needs_root`].
    pub fn needs_root(&self) -> bool {
        self.clean.needs_root()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{OwnerKind, PrivilegedOp, ToolchainManager};

    fn item(clean: CleanMethod) -> Item {
        Item {
            path: PathBuf::from("/var/cache/pacman/pkg"),
            category: Category::PackageCaches,
            safety: Safety::Regenerates,
            clean,
            size_bytes: 1024,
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

    #[test]
    fn item_needs_root_follows_its_clean_method() {
        let privileged = item(CleanMethod::Privileged {
            op: PrivilegedOp::CoredumpClean,
        });
        assert!(privileged.needs_root());
        let tree = item(CleanMethod::RemoveTree {
            path: PathBuf::from("/home/u/proj/target"),
        });
        assert!(!tree.needs_root());
        let tool = item(CleanMethod::ToolCommand {
            argv: vec!["cargo".into(), "clean".into()],
        });
        assert!(!tool.needs_root());
    }

    #[test]
    fn serialises_the_note_beside_the_other_fields() {
        let mut it = item(CleanMethod::RemoveTree {
            path: PathBuf::from("/x"),
        });
        let json = serde_json::to_value(&it).unwrap();
        assert_eq!(json["note"], serde_json::Value::Null);
        assert_eq!(json["recurrenceTip"], serde_json::Value::Null);
        assert_eq!(json["owner"], serde_json::Value::Null);
        assert_eq!(json["unavailable"], serde_json::Value::Null);
        it.note = Some("Close Firefox first.");
        it.owner = Some(Owner {
            kind: OwnerKind::Repo,
            group: Some(PathBuf::from("/r")),
            worktree: None,
        });
        it.unavailable = Some("Install pacman-contrib.");
        let json = serde_json::to_value(&it).unwrap();
        assert_eq!(json["note"], "Close Firefox first.");
        assert_eq!(json["unavailable"], "Install pacman-contrib.");
        assert_eq!(
            json["owner"],
            serde_json::json!({"kind": "repo", "group": "/r", "worktree": null})
        );
    }

    #[test]
    fn serialises_the_toolchain_as_null_or_a_camel_case_object() {
        let mut it = item(CleanMethod::RemoveTree {
            path: PathBuf::from("/x"),
        });
        let json = serde_json::to_string(&it).unwrap();
        assert!(json.contains(r#""toolchain":null"#), "{json}");
        it.toolchain = Some(Toolchain {
            manager: ToolchainManager::Nvm,
            tool: "node".to_owned(),
            version: "v20.11.0".to_owned(),
            installed_at: None,
            unpinned: false,
        });
        let json = serde_json::to_value(&it).unwrap();
        assert_eq!(
            json["toolchain"],
            serde_json::json!({
                "manager": "nvm",
                "tool": "node",
                "version": "v20.11.0",
                "installedAt": null,
                "unpinned": false,
            })
        );
    }

    #[test]
    fn serialises_the_snapshot_as_null_or_a_camel_case_object() {
        let mut it = item(CleanMethod::RemoveTree {
            path: PathBuf::from("/x"),
        });
        let json = serde_json::to_string(&it).unwrap();
        assert!(json.contains(r#""snapshot":null"#), "{json}");
        it.snapshot = Some(SnapshotMeta {
            config: "root".to_owned(),
            number: 43,
            kind: "post".to_owned(),
            date: "Tue 13 Oct 2026 10:05:00".to_owned(),
            description: "pacman -Syu".to_owned(),
            cleanup: "number".to_owned(),
            pre_number: Some(42),
        });
        let json = serde_json::to_value(&it).unwrap();
        assert_eq!(
            json["snapshot"],
            serde_json::json!({
                "config": "root",
                "number": 43,
                "kind": "post",
                "date": "Tue 13 Oct 2026 10:05:00",
                "description": "pacman -Syu",
                "cleanup": "number",
                "preNumber": 42,
            })
        );
    }

    #[test]
    fn serialises_the_game_as_null_or_a_camel_case_object() {
        let mut it = item(CleanMethod::RemoveTree {
            path: PathBuf::from("/x"),
        });
        let json = serde_json::to_string(&it).unwrap();
        assert!(json.contains(r#""game":null"#), "{json}");
        it.game = Some(SteamGame {
            appid: 570,
            name: "Dota 2".to_owned(),
            library: PathBuf::from("/mnt/games/SteamLibrary"),
        });
        let json = serde_json::to_value(&it).unwrap();
        assert_eq!(
            json["game"],
            serde_json::json!({
                "appid": 570,
                "name": "Dota 2",
                "library": "/mnt/games/SteamLibrary",
            })
        );
    }

    #[test]
    fn serialises_no_project_as_null() {
        let mut it = item(CleanMethod::RemoveTree {
            path: PathBuf::from("/x"),
        });
        let json = serde_json::to_string(&it).unwrap();
        assert!(json.contains(r#""project":null"#), "{json}");
        assert!(json.contains(r#""unavailable":null"#), "{json}");
        it.project = Some(ProjectGroup::Repo {
            repo_root: PathBuf::from("/p/main"),
        });
        let json = serde_json::to_value(&it).unwrap();
        assert_eq!(
            json["project"],
            serde_json::json!({"kind": "repo", "repoRoot": "/p/main"})
        );
    }
}
