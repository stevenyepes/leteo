//! Ollama models in the user's own install, `~/.ollama/models`, as `ollama
//! list` reports them.
//!
//! A model is a manifest naming layers, and layers are blobs shared between
//! models, so no directory or blob is ever one model's alone. The probe lists
//! the models instead, one Item each, removed by `ollama rm <model>`, which
//! frees a layer only once no model uses it (D227). No Item ever names a
//! blob. Each Item's path is the model's manifest, so every path is unique
//! (D129, D190). A model is the user's call — pulling it again can take
//! hours — so it is never pre-selected.
//!
//! `ollama` is not in the Plan's allowlist yet: adding a program there is an
//! AGENTS.md §6 Gate, so until it is approved the Items are listed but the Plan
//! refuses them, as it refuses `rustup toolchain uninstall` (D190).
//!
//! The detector claims `~/.ollama/models`, which ties the probe to the Volume
//! holding it (D105). That walked Item is never listed: when the probe
//! succeeds the models replace it, and when it fails — the server not running,
//! output that does not parse — or `ollama` is not installed, it is kept as a
//! reading, so the space is shown but nothing offers to remove it.

use std::collections::BTreeSet;
use std::path::Path;

use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::adapters::ollama::{manifest_path, parse_list, Model};
use crate::domain::{
    is_unsafe_display_char, Category, CleanMethod, HostContext, Item, ProbeReading, Safety,
    Staleness,
};

/// The ollama binary the probe and every removal run.
const OLLAMA: &str = "/usr/bin/ollama";

/// The probe: the models the running server holds.
const ARGV: &[&str] = &[OLLAMA, "list"];

/// The caution on every model.
const NOTE: &str = "Layers shared with other models are freed only when the last model \
     using them is removed. The size is the one ollama list rounds to.";

/// Claims `~/.ollama/models` and reads `ollama list` into one Large files &
/// games Item per model.
pub const DETECTOR: Detector = Detector {
    id: "ollama",
    label: "Ollama model",
    signature: Signature::Probe {
        argv: ARGV,
        claims: Some("~/.ollama/models"),
        read,
    },
    category: Category::LargeFilesGames,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: no_model,
    orphaned: never_orphaned,
    note: Some(NOTE),
};

/// The walked models directory is never listed as an Item ([`read`] drops
/// it), and is never removed as a tree: `ollama rm` with no model, which
/// removes nothing and which the Plan refuses.
fn no_model(_: &Candidate<'_>) -> CleanMethod {
    CleanMethod::ToolCommand {
        argv: [OLLAMA, "rm"].map(String::from).to_vec(),
    }
}

/// What the probe found. On success, one Item per listed model, at its
/// manifest under the walked models directory. A missing `ollama` is no
/// error; output that does not parse, a non-zero exit or any other failure is
/// the Category's error. In those cases no Item is listed, and the walked
/// directory, if any, is kept as a [`leftover`] reading.
fn read(run: ProbeRun<'_>, walked: Vec<(Item, bool)>, _host: &HostContext) -> Findings {
    let error = match run {
        ProbeRun::Printed { stdout } => match parse_list(stdout) {
            Ok(models) => {
                return Findings {
                    items: walked
                        .first()
                        .map(|(dir, _)| items_of(&dir.path, &models))
                        .unwrap_or_default(),
                    ..Findings::default()
                }
            }
            Err(err) => Some(format!("could not read ollama list: {err}")),
        },
        ProbeRun::Exited { message, .. } | ProbeRun::Failed { message } => {
            Some(message.to_string())
        }
        ProbeRun::NotInstalled => None,
    };
    Findings {
        readings: leftover(&walked),
        error,
        ..Findings::default()
    }
}

/// One Item per model under `models`, sized as listed. A name that starts
/// with `-` would be read as an option, one holding a control or bidi
/// character could render differently from what runs, and one with no
/// manifest path cannot be listed at a unique path, so each is skipped, as is
/// a second model at an already listed path.
fn items_of(models: &Path, listed: &[Model]) -> Vec<(Item, bool)> {
    let mut seen = BTreeSet::new();
    listed
        .iter()
        .filter(|m| !m.name.starts_with('-') && !m.name.chars().any(is_unsafe_display_char))
        .filter_map(|m| Some((m, manifest_path(models, &m.name)?)))
        .filter(|(_, path)| seen.insert(path.clone()))
        .map(|(m, path)| {
            let item = Item {
                path,
                category: DETECTOR.category,
                safety: DETECTOR.safety,
                clean: CleanMethod::ToolCommand {
                    argv: vec![OLLAMA.to_string(), "rm".to_string(), m.name.clone()],
                },
                size_bytes: m.size_bytes,
                staleness: Staleness::Unknown,
                orphaned: false,
                project: None,
                detector: DETECTOR.id,
                label: DETECTOR.label,
                recurrence_tip: None,
                note: Some(NOTE),
                owner: None,
                unavailable: None,
                toolchain: None,
                snapshot: None,
                game: None,
            };
            (item, true)
        })
        .collect()
}

/// The models directory the walk claimed, as a reading: shown, never
/// plannable. Its label marks an incomplete size as a lower bound.
fn leftover(walked: &[(Item, bool)]) -> Vec<ProbeReading> {
    walked
        .first()
        .map(|(dir, complete)| ProbeReading {
            label: if *complete {
                format!("Ollama models, {}", dir.path.display())
            } else {
                format!(
                    "Ollama models, {} (could not be read in full)",
                    dir.path.display()
                )
            },
            size_bytes: dir.size_bytes,
        })
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, HOME};
    use crate::detectors::scan::category_result;
    use crate::domain::{DirEvidence, ItemId, Plan, PlanError, ScanResult, Settings, Staleness};
    use std::path::{Component, PathBuf};

    const LIST: &str = include_str!("../adapters/fixtures/ollama-list.txt");
    const NOT_RUNNING: &str = include_str!("../adapters/fixtures/ollama-not-running.txt");
    const MODELS: &str = "/home/ana/.ollama/models";

    /// The models directory, as the walk claims it.
    fn walked() -> (Item, bool) {
        let dir = DirEvidence {
            path: PathBuf::from(MODELS),
            ..DirEvidence::default()
        };
        (
            item_at(&DETECTOR, &dir, &HostContext::default(), 30_000_000_000),
            true,
        )
    }

    fn printed(stdout: &str) -> Findings {
        read(
            ProbeRun::Printed { stdout },
            vec![walked()],
            &HostContext::default(),
        )
    }

    fn rm(name: &str) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: vec!["/usr/bin/ollama".into(), "rm".into(), name.into()],
        }
    }

    #[test]
    fn the_fixture_gives_one_item_per_listed_model_and_drops_the_walked_dir() {
        let found = printed(LIST);
        assert_eq!(found.error, None);
        assert_eq!(found.denied, None);
        assert_eq!(found.readings, []);
        let listed = parse_list(LIST).expect("the fixture parses");
        assert_eq!(found.items.len(), listed.len());
        assert_eq!(found.items.len(), 5);
        for ((item, complete), model) in found.items.iter().zip(&listed) {
            assert_eq!(item.clean, rm(&model.name));
            assert_eq!(item.size_bytes, model.size_bytes);
            assert!(complete);
            assert_eq!(item.category, Category::LargeFilesGames);
            assert_eq!(item.safety, Safety::YourCall);
            assert_eq!(item.staleness, Staleness::Unknown);
            assert_eq!(item.detector, "ollama");
            assert_eq!(item.label, "Ollama model");
            assert_eq!(item.note, Some(NOTE));
            assert!(!item.needs_root());
            assert_ne!(item.path, PathBuf::from(MODELS));
        }
        let paths: BTreeSet<_> = found.items.iter().map(|(i, _)| &i.path).collect();
        assert_eq!(paths.len(), found.items.len(), "paths are unique");
        assert_eq!(
            found.items[0].0.path,
            PathBuf::from(MODELS).join("manifests/registry.ollama.ai/library/llama3.2/latest")
        );
        assert_eq!(
            found.items[3].0.path,
            PathBuf::from(MODELS).join("manifests/hf.co/bartowski/Llama-3.2-1B-GGUF/Q4_K_M")
        );
    }

    #[test]
    fn no_item_names_a_blob_or_removes_a_tree() {
        for (item, _) in printed(LIST).items {
            let CleanMethod::ToolCommand { argv } = &item.clean else {
                panic!("{:?} is not ollama rm", item.clean);
            };
            assert_eq!(argv[..2], ["/usr/bin/ollama", "rm"]);
            assert_eq!(argv.len(), 3);
            assert!(
                !item
                    .path
                    .components()
                    .any(|c| c == Component::Normal("blobs".as_ref())),
                "{:?}",
                item.path
            );
            let named = argv.iter().map(String::as_str).chain(item.path.to_str());
            for arg in named {
                assert!(!arg.contains("blobs"), "{arg}");
                assert!(!arg.contains("sha256-"), "{arg}");
            }
        }
    }

    #[test]
    fn the_server_not_running_is_an_error_with_the_walked_dir_as_a_reading() {
        let found = read(
            ProbeRun::Exited {
                stderr: NOT_RUNNING.trim(),
                message: "ollama exited with status 1",
            },
            vec![walked()],
            &HostContext::default(),
        );
        assert_eq!(found.error.as_deref(), Some("ollama exited with status 1"));
        assert_eq!(found.items, []);
        assert_eq!(found.denied, None);
        assert_eq!(
            found.readings,
            [ProbeReading {
                label: format!("Ollama models, {MODELS}"),
                size_bytes: 30_000_000_000,
            }]
        );
    }

    #[test]
    fn a_failure_or_unparsed_output_is_an_error_with_the_reading() {
        let failed = read(
            ProbeRun::Failed {
                message: "ollama timed out",
            },
            vec![walked()],
            &HostContext::default(),
        );
        assert_eq!(failed.error.as_deref(), Some("ollama timed out"));
        assert_eq!(failed.items, []);
        assert_eq!(failed.readings.len(), 1);

        let unparsed = printed("llama3.2:latest  a80c4f17acd5  2.0 GB  now\n");
        assert_eq!(unparsed.items, []);
        assert_eq!(unparsed.readings.len(), 1);
        let error = unparsed.error.expect("an error");
        assert!(error.starts_with("could not read ollama list: "), "{error}");
    }

    #[test]
    fn not_installed_keeps_the_reading_with_no_error() {
        let (dir, _) = walked();
        let found = read(
            ProbeRun::NotInstalled,
            vec![(dir, false)],
            &HostContext::default(),
        );
        assert_eq!(found.error, None);
        assert_eq!(found.items, []);
        assert_eq!(
            found.readings,
            [ProbeReading {
                label: format!("Ollama models, {MODELS} (could not be read in full)"),
                size_bytes: 30_000_000_000,
            }]
        );
    }

    #[test]
    fn an_unsafe_name_is_skipped() {
        let header = "NAME    ID    SIZE    MODIFIED\n";
        let stdout = format!(
            "{header}-evil:latest    a1    1 GB    now\nbad\u{202E}name:latest    a2    1 GB    now\na/b/c/d:x    a3    1 GB    now\nok:latest    a4    2 GB    now\n"
        );
        let found = printed(&stdout);
        let names: Vec<_> = found.items.iter().map(|(i, _)| i.clean.clone()).collect();
        assert_eq!(names, [rm("ok:latest")]);
    }

    #[test]
    fn the_header_alone_lists_nothing() {
        let empty = include_str!("../adapters/fixtures/ollama-list-empty.txt");
        assert_eq!(printed(empty), Findings::default());
    }

    #[test]
    fn the_plan_refuses_an_ollama_item_until_ollama_rm_is_allowlisted() {
        let items: Vec<Item> = printed(LIST).items.into_iter().map(|(i, _)| i).collect();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        assert!(matches!(
            Plan::from_selection(&scan, &[ItemId(0)], &[]),
            Err(PlanError::UnlistedProgram { .. })
        ));
    }

    #[test]
    fn no_item_is_preselected_even_orphaned_or_stale() {
        let found = printed(LIST);
        let found = Findings {
            items: found
                .items
                .into_iter()
                .map(|(mut item, complete)| {
                    item.orphaned = true;
                    item.staleness = Staleness::Explicit { at: 0 };
                    (item, complete)
                })
                .collect(),
            ..found
        };
        let result = category_result(
            DETECTOR.id,
            DETECTOR.category,
            DETECTOR.label,
            found,
            1_800_000_000,
            &Settings::default(),
        );
        assert_eq!(result.items.len(), 5);
        assert!(result.items.iter().all(|i| !i.preselected));
    }

    #[test]
    fn the_probe_lists_and_never_removes() {
        let Signature::Probe { argv, claims, .. } = DETECTOR.signature else {
            panic!("ollama is a probe");
        };
        assert_eq!(argv, ["/usr/bin/ollama", "list"]);
        assert_eq!(claims, Some("~/.ollama/models"));
    }

    #[test]
    fn claims_only_the_models_dir() {
        assert!(matches_at(&DETECTOR, MODELS));
        for path in [
            "/home/ana/.ollama",
            "/home/ana/.ollama/models/blobs",
            "/home/ana/.ollama/models/manifests",
            "/usr/share/ollama/.ollama/models",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }
}
