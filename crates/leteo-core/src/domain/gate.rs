use super::StepOutcome;

/// The polkit launcher a gated Step runs through: the only way Leteo runs
/// anything as root (AGENTS.md §2). One launch per gated Step (D11).
pub const PKEXEC: &str = "/usr/bin/pkexec";

/// The installed helper [`PKEXEC`] launches for a gated Step. It reads one
/// op as JSON on stdin and exits with one of its own codes, 0 to 9 (D42).
pub const HELPER: &str = "/usr/lib/leteo/leteo-helper";

/// The polkit action that authorises [`HELPER`], named in the Gate's hint.
pub const POLKIT_ACTION: &str = "com.stvcloud.leteo.helper";

/// The polkit action file that defines [`POLKIT_ACTION`] and gives it
/// `auth_admin_keep`, so a Run with several Gates asks once in a while,
/// not at each one (D11).
/// Without it pkexec asks about its generic action instead (D183).
pub const POLKIT_POLICY: &str = "/usr/share/polkit-1/actions/com.stvcloud.leteo.helper.policy";

/// The arguments [`PKEXEC`] gets for a Gate: [`HELPER`], and before it
/// `--disable-internal-agent`, so with no polkit agent running pkexec exits
/// 127 at once instead of asking for a password on a terminal (D184). The
/// helper itself gets no argument.
pub const PKEXEC_ARGS: &[&str] = &["--disable-internal-agent", HELPER];

/// The helper's audit log: root-owned, mode 0644, so readable without root.
pub const AUDIT_LOG: &str = "/var/log/leteo/audit.jsonl";

/// The one rotated copy of [`AUDIT_LOG`], kept when it reaches 5 MiB.
pub const AUDIT_LOG_ROTATED: &str = "/var/log/leteo/audit.jsonl.1";

/// A Gate's whole launch argv, [`PKEXEC`] then [`PKEXEC_ARGS`]: what is
/// spawned and what the Gate card shows, from this one source.
pub fn gate_launch() -> Vec<String> {
    std::iter::once(PKEXEC)
        .chain(PKEXEC_ARGS.iter().copied())
        .map(str::to_owned)
        .collect()
}

/// The user's answer to a Gate the Run is waiting on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GateDecision {
    /// Do not run the Step; it ends [`GateSkipReason::ByYou`], or
    /// [`GateSkipReason::HelperMissing`] when the helper is not installed.
    Skip,
    /// Launch [`HELPER`] through [`PKEXEC`], which asks polkit.
    Authenticate,
}

/// Why a Gate ended [`StepOutcome::GateSkipped`]. Each is the user's choice
/// or the system's answer, never a failure (D11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GateSkipReason {
    /// The user chose Skip.
    ByYou,
    /// The user dismissed the polkit dialog: pkexec exited 126.
    PolkitDismissed,
    /// polkit did not authorise the request, or could not ask: pkexec
    /// exited 127.
    PolkitDenied,
    /// The helper is not installed, so the Gate could only be skipped.
    HelperMissing,
    /// The user did not answer the Gate before its wait timed out, so it
    /// launched nothing. Not the user's Skip, and never a failure.
    TimedOut,
    /// The user stopped the Run while the Gate waited for an answer, so it
    /// launched nothing.
    Stopped,
}

/// How a Gate ended, from the exit status of [`PKEXEC`] running [`HELPER`].
///
/// 0 is [`StepOutcome::Done`]. 126 and 127 are pkexec's own; pkexec(1),
/// RETURN VALUE, verbatim as of polkit 125 (earlier releases spell it
/// "occured"):
///
/// > Upon successful completion, the return value is the return value of
/// > PROGRAM. If the calling process is not authorized or an authorization
/// > could not be obtained through authentication or an error occurred,
/// > pkexec exits with a return value of 127. If the authorization could
/// > not be obtained because the user dismissed the authentication dialog,
/// > pkexec exits with a return value of 126.
///
/// So 127 also covers an error, such as a [`HELPER`] that is gone: the
/// engine re-checks that the helper is installed right before it launches,
/// so a helper removed after the Gate began waiting is skipped as
/// [`GateSkipReason::HelperMissing`], not read as polkit's answer.
/// Launched with `--disable-internal-agent` ([`PKEXEC_ARGS`]), no
/// authentication agent running also exits 127. D11 maps both to
/// [`StepOutcome::GateSkipped`]. The helper's codes stop at 9 (D42), so
/// anything else, a signal, or no status at all is
/// [`StepOutcome::Failed`] with `stderr_tail`.
pub fn gate_outcome(
    exit_code: Option<i32>,
    signal: Option<i32>,
    stderr_tail: Vec<String>,
) -> StepOutcome {
    match exit_code {
        Some(0) => StepOutcome::Done,
        Some(126) => StepOutcome::GateSkipped {
            reason: GateSkipReason::PolkitDismissed,
        },
        Some(127) => StepOutcome::GateSkipped {
            reason: GateSkipReason::PolkitDenied,
        },
        _ => StepOutcome::Failed {
            exit_code,
            signal,
            stderr_tail,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(exit_code: Option<i32>, signal: Option<i32>, tail: &[&str]) -> StepOutcome {
        StepOutcome::Failed {
            exit_code,
            signal,
            stderr_tail: tail.iter().map(|line| line.to_string()).collect(),
        }
    }

    #[test]
    fn a_gate_launches_pkexec_without_its_internal_agent_then_the_helper() {
        assert_eq!(
            gate_launch(),
            [
                "/usr/bin/pkexec",
                "--disable-internal-agent",
                "/usr/lib/leteo/leteo-helper"
            ]
        );
    }

    #[test]
    fn gate_outcome_maps_every_exit_status() {
        let tail = ["leteo-helper: op failed"];
        let skipped = |reason| StepOutcome::GateSkipped { reason };
        let cases = [
            (Some(0), None, StepOutcome::Done),
            (Some(1), None, failed(Some(1), None, &tail)),
            (Some(3), None, failed(Some(3), None, &tail)),
            (Some(9), None, failed(Some(9), None, &tail)),
            (Some(126), None, skipped(GateSkipReason::PolkitDismissed)),
            (Some(127), None, skipped(GateSkipReason::PolkitDenied)),
            (Some(125), None, failed(Some(125), None, &tail)),
            (Some(128), None, failed(Some(128), None, &tail)),
            (Some(-1), None, failed(Some(-1), None, &tail)),
            (None, Some(9), failed(None, Some(9), &tail)),
            (None, None, failed(None, None, &tail)),
        ];
        for case in cases {
            let (exit_code, signal, expected) = case.clone();
            let lines = tail.iter().map(|line| line.to_string()).collect();
            assert_eq!(gate_outcome(exit_code, signal, lines), expected, "{case:?}");
        }
    }

    #[test]
    fn a_gate_skipped_outcome_serialises_each_reason() {
        let cases = [
            (GateSkipReason::ByYou, "by-you"),
            (GateSkipReason::PolkitDismissed, "polkit-dismissed"),
            (GateSkipReason::PolkitDenied, "polkit-denied"),
            (GateSkipReason::HelperMissing, "helper-missing"),
            (GateSkipReason::TimedOut, "timed-out"),
            (GateSkipReason::Stopped, "stopped"),
        ];
        for case in cases {
            let (reason, wire) = case;
            let json = serde_json::json!({ "outcome": "gate-skipped", "reason": wire });
            let outcome = StepOutcome::GateSkipped { reason };
            assert_eq!(serde_json::to_value(&outcome).unwrap(), json, "{case:?}");
            assert_eq!(
                serde_json::from_value::<StepOutcome>(json).unwrap(),
                outcome,
                "{case:?}"
            );
        }
    }

    #[test]
    fn a_gate_decision_reads_only_skip_or_authenticate() {
        let cases = [
            ("\"skip\"", Some(GateDecision::Skip)),
            ("\"authenticate\"", Some(GateDecision::Authenticate)),
            ("\"Skip\"", None),
            ("\"auth\"", None),
            ("\"\"", None),
            ("1", None),
        ];
        for case in cases {
            let (json, expected) = case;
            assert_eq!(
                serde_json::from_str::<GateDecision>(json).ok(),
                expected,
                "{case:?}"
            );
        }
    }
}
