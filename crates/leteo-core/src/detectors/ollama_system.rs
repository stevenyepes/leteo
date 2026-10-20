//! Ollama models in the system install, `/usr/share/ollama/.ollama`, where
//! the upstream install script keeps them for the `ollama` service.
//!
//! The service's user owns the directory, so the walk cannot measure it and
//! the user cannot remove a model from it with `rm`. The detector claims it,
//! so the walk attributes it here rather than listing it as denied (D74), and
//! shows it as a reading that names the command to use, with a permission
//! denial. It lists no Item, so nothing here is plannable and nothing runs as
//! root (D227).

use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, DeniedReason, HostContext, Item, ProbeReading, Safety};

/// Where the system install keeps its models.
const DATA_DIR: &str = "/usr/share/ollama/.ollama";

/// Claims `/usr/share/ollama/.ollama` and shows it as one denied reading.
pub const DETECTOR: Detector = Detector {
    id: "ollama-system",
    label: "Ollama model (system)",
    signature: Signature::Probe {
        argv: &["/usr/bin/ollama", "list"],
        claims: Some(DATA_DIR),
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
    note: None,
};

/// The walked directory is never listed as an Item ([`read`] drops it), and
/// is never removed as a tree: `ollama rm` with no model, which removes
/// nothing and which the Plan refuses.
fn no_model(_: &Candidate<'_>) -> CleanMethod {
    CleanMethod::ToolCommand {
        argv: ["/usr/bin/ollama", "rm"].map(String::from).to_vec(),
    }
}

/// Whatever the probe did, the walked directory, if any, as one reading
/// naming `ollama rm`, with a permission denial; no walked directory is
/// nothing. The output is never read: it cannot tell which server answered.
fn read(_run: ProbeRun<'_>, walked: Vec<(Item, bool)>, _host: &HostContext) -> Findings {
    let Some((dir, complete)) = walked.first() else {
        return Findings::default();
    };
    let suffix = if *complete {
        ""
    } else {
        " (could not be read in full)"
    };
    Findings {
        readings: vec![ProbeReading {
            label: format!(
                "System Ollama models, {}: owned by the ollama service; remove a model with \
                 ollama rm <model>{suffix}",
                dir.path.display()
            ),
            size_bytes: dir.size_bytes,
        }],
        denied: Some(DeniedReason::PermissionDenied),
        ..Findings::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::DirEvidence;
    use std::path::PathBuf;

    const LIST: &str = include_str!("../adapters/fixtures/ollama-list.txt");

    fn walked(complete: bool) -> (Item, bool) {
        let dir = DirEvidence {
            path: PathBuf::from(DATA_DIR),
            ..DirEvidence::default()
        };
        (
            item_at(&DETECTOR, &dir, &HostContext::default(), 4096),
            complete,
        )
    }

    fn runs() -> [ProbeRun<'static>; 4] {
        [
            ProbeRun::Printed { stdout: LIST },
            ProbeRun::NotInstalled,
            ProbeRun::Exited {
                stderr: "Error: could not connect to ollama app, is it running?",
                message: "ollama exited with status 1",
            },
            ProbeRun::Failed {
                message: "ollama timed out",
            },
        ]
    }

    #[test]
    fn a_walked_system_install_is_one_denied_reading_naming_ollama_rm() {
        for run in runs() {
            let found = read(run, vec![walked(true)], &HostContext::default());
            assert_eq!(found.items, [], "{run:?}");
            assert_eq!(found.error, None, "{run:?}");
            assert_eq!(
                found.denied,
                Some(DeniedReason::PermissionDenied),
                "{run:?}"
            );
            assert_eq!(found.readings.len(), 1, "{run:?}");
            let reading = &found.readings[0];
            assert_eq!(
                reading.label,
                "System Ollama models, /usr/share/ollama/.ollama: owned by the ollama \
                 service; remove a model with ollama rm <model>"
            );
            assert!(reading.label.contains("ollama rm"));
            assert_eq!(reading.size_bytes, 4096);
        }
    }

    #[test]
    fn an_incomplete_size_is_marked_as_a_lower_bound() {
        let found = read(
            ProbeRun::NotInstalled,
            vec![walked(false)],
            &HostContext::default(),
        );
        assert!(
            found.readings[0]
                .label
                .ends_with("ollama rm <model> (could not be read in full)"),
            "{:?}",
            found.readings
        );
    }

    #[test]
    fn nothing_walked_is_nothing() {
        for run in runs() {
            assert_eq!(
                read(run, vec![], &HostContext::default()),
                Findings::default(),
                "{run:?}"
            );
        }
    }

    #[test]
    fn claims_only_the_system_data_dir() {
        assert!(matches_at(&DETECTOR, DATA_DIR));
        for path in [
            "/usr/share/ollama",
            "/usr/share/ollama/.ollama/models",
            "/home/ana/.ollama/models",
            "/var/lib/ollama",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }
}
