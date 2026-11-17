//! .NET: the NuGet global packages folder, `~/.nuget/packages` by default,
//! and each project's output, the `bin/` and `obj/` directories beside a
//! `*.csproj`, `*.fsproj` or `*.vbproj`.
//!
//! NuGet restores every package and MSBuild rebuilds both directories on the
//! next build, so every Item regenerates. `bin/` and `obj/` are removed with
//! `rm`, never `dotnet clean`: that runs the project's own MSBuild targets
//! and leaves `obj/` behind (D282).
//!
//! `dotnet nuget locals global-packages --clear` takes no path: NuGet clears
//! the folder it resolves from `NUGET_PACKAGES` and its `NuGet.Config` files.
//! So it is used only when a probe reported the folder claimed, and the Step
//! shows that path beside the command (D280, D282). Never `locals all`: it
//! also clears caches the Item never shows.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, EntryKind, Safety, NUGET_PACKAGES};

/// The project file extensions whose presence beside a directory makes it a
/// .NET project's.
const PROJECT_EXTENSIONS: &[&str] = &[".csproj", ".fsproj", ".vbproj"];

/// When a project's output was last written: the newest of its child
/// directories, read from the directory alone.
const NEWEST_CHILD_DIR: StalenessSignal = StalenessSignal::NewestMtime {
    files: &[],
    child_dirs: true,
    nested_dirs: &[],
};

/// Claims the NuGet global packages folder as one Item: the path `dotnet
/// nuget locals global-packages --list` reported, when the host supplied it,
/// else the default.
///
/// Its clean method depends on the host (D39): `dotnet nuget locals
/// global-packages --clear` when `dotnet` is installed and the host reported
/// this folder; otherwise the tree is removed.
pub const NUGET: Detector = Detector {
    id: "nuget-packages",
    label: "NuGet package cache",
    signature: Signature::ToolPath {
        key: NUGET_PACKAGES,
        default: "~/.nuget/packages",
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: clean_packages,
    orphaned: never_orphaned,
    note: None,
};

/// Claims a `bin/` directory beside a .NET project file.
pub const BIN: Detector = Detector {
    id: "dotnet-bin",
    label: ".NET build output",
    signature: Signature::DirNamed {
        dir_name: "bin",
        accept: beside_dotnet_project,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: NEWEST_CHILD_DIR,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// Claims an `obj/` directory beside a .NET project file.
pub const OBJ: Detector = Detector {
    id: "dotnet-obj",
    label: ".NET intermediate output",
    signature: Signature::DirNamed {
        dir_name: "obj",
        accept: beside_dotnet_project,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: NEWEST_CHILD_DIR,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// `dotnet nuget locals global-packages --clear`, shown with the folder it
/// removes, when the host has `dotnet` and reported this folder; otherwise
/// `rm -rf` of the folder itself.
fn clean_packages(c: &Candidate<'_>) -> CleanMethod {
    if c.host.has_command("dotnet")
        && c.host.tool_path(NUGET_PACKAGES) == Some(c.dir.path.as_path())
    {
        CleanMethod::ToolCommandAt {
            argv: ["dotnet", "nuget", "locals", "global-packages", "--clear"]
                .map(String::from)
                .to_vec(),
            path: c.dir.path.clone(),
        }
    } else {
        remove_tree(c)
    }
}

/// Whether the candidate's parent holds a regular file whose name ends in
/// one of [`PROJECT_EXTENSIONS`] (a symlink or a directory does not count),
/// and the parent is not home: a stray project file in home must never turn
/// `~/bin`, which holds the user's own scripts, into a pre-selected Item.
fn beside_dotnet_project(c: &Candidate<'_>) -> bool {
    c.parent.is_some_and(|p| {
        p.path != c.home
            && p.entries.iter().any(|e| {
                e.kind == EntryKind::File
                    && PROJECT_EXTENSIONS
                        .iter()
                        .any(|ext| e.name.len() > ext.len() && e.name.ends_with(ext))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, item_beside, matches_at, HOME};
    use crate::domain::{DirEvidence, Entry, HostContext, ProjectContext, Staleness};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const PACKAGES: &str = "/home/ana/.nuget/packages";
    const PROJ: &str = "/home/ana/code/app";

    fn dir(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    /// `path`, holding one entry `name` of `kind`.
    fn holding(path: &str, name: &str, kind: EntryKind) -> DirEvidence {
        DirEvidence {
            entries: vec![Entry {
                name: name.into(),
                kind,
            }],
            ..dir(path)
        }
    }

    fn host(dotnet: bool, reported: Option<&str>) -> HostContext {
        HostContext {
            commands: if dotnet {
                BTreeSet::from(["dotnet".to_string()])
            } else {
                BTreeSet::new()
            },
            tool_paths: reported
                .map(|p| BTreeMap::from([(NUGET_PACKAGES.to_string(), PathBuf::from(p))]))
                .unwrap_or_default(),
            ..HostContext::default()
        }
    }

    /// Whether `detector` matches the directory at `path` whose parent is
    /// `parent`.
    fn matches_beside(detector: &Detector, path: &str, parent: &DirEvidence) -> bool {
        let (dir, project, host) = (dir(path), ProjectContext::default(), HostContext::default());
        detector.matches(&Candidate {
            dir: &dir,
            parent: Some(parent),
            grandparent: None,
            project: &project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    #[test]
    fn claims_only_the_default_folder_when_the_host_gave_no_path() {
        assert!(matches_at(&NUGET, PACKAGES));
        for path in [
            "/home/ana/.nuget",
            "/home/ana/.nuget/packages/newtonsoft.json",
            "/home/ana/.local/share/NuGet/http-cache",
            "/home/bea/.nuget/packages",
        ] {
            assert!(!matches_at(&NUGET, path), "{path}");
        }
    }

    #[test]
    fn a_host_folder_replaces_the_default() {
        let host = host(false, Some("/data/nuget"));
        let project = ProjectContext::default();
        let matches = |path: &str| {
            NUGET.matches(&Candidate {
                dir: &dir(path),
                parent: None,
                grandparent: None,
                project: &project,
                home: Path::new(HOME),
                host: &host,
            })
        };
        assert!(matches("/data/nuget"));
        assert!(!matches(PACKAGES));
    }

    #[test]
    fn cleans_through_dotnet_at_the_reported_folder() {
        let item = item_at(
            &NUGET,
            &dir("/data/nuget"),
            &host(true, Some("/data/nuget")),
            10,
        );
        assert_eq!(
            item.clean.display(),
            "dotnet nuget locals global-packages --clear  # /data/nuget"
        );
    }

    #[test]
    fn removes_the_folder_without_dotnet_or_without_a_reported_path() {
        let tree = CleanMethod::RemoveTree {
            path: PathBuf::from(PACKAGES),
        };
        for host in [
            host(true, None),
            host(false, None),
            host(false, Some(PACKAGES)),
            host(true, Some("/data/nuget")),
        ] {
            let item = item_at(&NUGET, &dir(PACKAGES), &host, 10);
            assert_eq!(item.clean, tree, "{host:?}");
        }
    }

    #[test]
    fn output_is_claimed_beside_each_project_file() {
        for project in ["App.csproj", "Lib.fsproj", "Old.vbproj"] {
            let parent = holding(PROJ, project, EntryKind::File);
            assert!(matches_beside(&BIN, &format!("{PROJ}/bin"), &parent));
            assert!(matches_beside(&OBJ, &format!("{PROJ}/obj"), &parent));
        }
    }

    #[test]
    fn output_is_refused_without_a_regular_project_file() {
        let parents = [
            dir(PROJ),
            holding(PROJ, "App.sln", EntryKind::File),
            holding(PROJ, ".csproj", EntryKind::File),
            holding(PROJ, "App.csproj.user", EntryKind::File),
            holding(PROJ, "App.csproj", EntryKind::Symlink),
            holding(PROJ, "App.csproj", EntryKind::Dir),
        ];
        for parent in &parents {
            assert!(!matches_beside(&BIN, &format!("{PROJ}/bin"), parent));
            assert!(!matches_beside(&OBJ, &format!("{PROJ}/obj"), parent));
        }
        assert!(!matches_at(&BIN, &format!("{PROJ}/bin")));
    }

    #[test]
    fn home_bin_is_never_claimed_beside_a_stray_project_file() {
        let parent = holding(HOME, "x.csproj", EntryKind::File);
        assert!(!matches_beside(&BIN, "/home/ana/bin", &parent));
        assert!(!matches_beside(&OBJ, "/home/ana/obj", &parent));
    }

    #[test]
    fn staleness_is_the_newest_child_dir() {
        let parent = holding(PROJ, "App.csproj", EntryKind::File);
        for (detector, name) in [(&BIN, "bin"), (&OBJ, "obj")] {
            let output = DirEvidence {
                dir_mtimes: BTreeMap::from([("Debug".into(), 100), ("Release".into(), 300)]),
                ..dir(&format!("{PROJ}/{name}"))
            };
            let item = item_beside(detector, &output, &parent, &HostContext::default(), 1);
            assert_eq!(
                item.staleness,
                Staleness::EvidenceMtime {
                    file: "Release".into(),
                    at: 300
                }
            );
        }
    }

    #[test]
    fn each_item_regenerates_and_is_never_orphaned() {
        let parent = holding(PROJ, "App.csproj", EntryKind::File);
        let cases = [
            (&NUGET, PACKAGES, Category::PackageCaches),
            (&BIN, "/home/ana/code/app/bin", Category::BuildArtifacts),
            (&OBJ, "/home/ana/code/app/obj", Category::BuildArtifacts),
        ];
        for (detector, path, category) in cases {
            let item = item_beside(detector, &dir(path), &parent, &HostContext::default(), 10);
            assert_eq!(item.detector, detector.id);
            assert_eq!(item.category, category, "{path}");
            assert_eq!(item.safety, Safety::Regenerates, "{path}");
            assert!(!item.orphaned, "{path}");
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(path)
                }
            );
        }
        assert_eq!(
            item_at(&NUGET, &dir(PACKAGES), &host(true, None), 1).staleness,
            Staleness::Unknown
        );
    }
}
