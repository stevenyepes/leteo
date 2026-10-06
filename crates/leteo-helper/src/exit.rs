//! The helper's process exit codes.
//!
//! These codes are the helper's own. A child's exit status is never passed
//! through: it goes to stderr and to the audit line's `statuses`, and the
//! helper exits with one of these. The table, with what each code means to the
//! caller, is in the crate docs.

/// How a helper run ended, as the process exit code its caller reads.
///
/// No variant uses 126 or 127, which pkexec returns for a dismissed or denied
/// authentication; 101, which a Rust panic exits with; or 128 and above, which
/// a shell reports for death by a signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// 0: every argv of the op's `commands()` exited 0.
    Ok,
    /// 1: an op command exited non-zero or was killed by a signal. The argvs
    /// after it did not run.
    OpFailed,
    /// 2: arguments were given, or stdin was unreadable, over the size cap,
    /// not JSON, an unknown op or field, or failed `validate()`.
    BadInput,
    /// 3: the effective uid is not 0, or could not be read. Checked first,
    /// before stdin is read.
    NotRoot,
    /// 4: `PKEXEC_UID` is unset or is not a decimal `u32`.
    NoCaller,
    /// 5: a root-side re-check refused the op: a package that is not an
    /// orphan, an unknown snapper config, or a protected snapshot (0, the
    /// running one or the default one).
    Rejected,
    /// 6: a lookup tool could not run, exited unexpectedly, timed out or
    /// printed output that does not parse.
    ProbeFailed,
    /// 7: an op's tool could not be started: it is missing or not
    /// executable, or the system could not create its process, its pipes or
    /// the threads relaying them. The argvs before it may have run.
    ToolMissing,
    /// 8: the audit log could not be prepared (its directory, rotation or
    /// open). Nothing was read, probed or run.
    AuditFailed,
    /// 9: the op ran, whatever its result, but its audit line could not be
    /// written. Stderr says what the op did.
    AuditIncomplete,
}

impl Exit {
    /// Every variant, in code order.
    pub const ALL: [Exit; 10] = [
        Exit::Ok,
        Exit::OpFailed,
        Exit::BadInput,
        Exit::NotRoot,
        Exit::NoCaller,
        Exit::Rejected,
        Exit::ProbeFailed,
        Exit::ToolMissing,
        Exit::AuditFailed,
        Exit::AuditIncomplete,
    ];

    /// The process exit code.
    pub fn code(self) -> u8 {
        match self {
            Exit::Ok => 0,
            Exit::OpFailed => 1,
            Exit::BadInput => 2,
            Exit::NotRoot => 3,
            Exit::NoCaller => 4,
            Exit::Rejected => 5,
            Exit::ProbeFailed => 6,
            Exit::ToolMissing => 7,
            Exit::AuditFailed => 8,
            Exit::AuditIncomplete => 9,
        }
    }

    /// The `result` the audit line records for this exit: `ok`, `failed` or
    /// `refused`. `None` for an exit that writes no line: the privilege
    /// refusals, which come before the audit log is touched, and the two audit
    /// failures.
    pub fn result(self) -> Option<&'static str> {
        match self {
            Exit::Ok => Some("ok"),
            Exit::OpFailed | Exit::ToolMissing => Some("failed"),
            Exit::BadInput | Exit::Rejected | Exit::ProbeFailed => Some("refused"),
            Exit::NotRoot | Exit::NoCaller | Exit::AuditFailed | Exit::AuditIncomplete => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Expands to an array of the listed variants, and does not compile
    /// unless the list names every variant of [`Exit`]: the match below has
    /// no wildcard arm.
    macro_rules! every_variant {
        ($($variant:ident),+ $(,)?) => {{
            let listed = |exit: Exit| match exit {
                $(Exit::$variant)|+ => exit,
            };
            [$(listed(Exit::$variant)),+]
        }};
    }

    #[test]
    fn no_exit_code_is_reserved_by_pkexec_or_the_runtime() {
        for e in Exit::ALL {
            let code = e.code();
            assert_ne!(code, 126, "{e:?} is pkexec's dismissed dialog");
            assert_ne!(code, 127, "{e:?} is pkexec's not authorised");
            assert_ne!(code, 101, "{e:?} is a Rust panic");
            assert!(code < 126, "{e:?} is {code}, at or above pkexec's range");
        }
    }

    #[test]
    fn exit_codes_are_distinct() {
        let codes: BTreeSet<u8> = Exit::ALL.iter().map(|e| e.code()).collect();
        assert_eq!(codes.len(), Exit::ALL.len());
    }

    #[test]
    fn all_lists_every_variant() {
        // A new variant fails to compile here until it is listed, and then
        // fails this assertion until `ALL` lists it too, in the same place.
        let every = every_variant!(
            Ok,
            OpFailed,
            BadInput,
            NotRoot,
            NoCaller,
            Rejected,
            ProbeFailed,
            ToolMissing,
            AuditFailed,
            AuditIncomplete,
        );
        assert_eq!(every, Exit::ALL);
    }

    #[test]
    fn codes_are_the_documented_ones() {
        let cases = [
            (Exit::Ok, 0),
            (Exit::OpFailed, 1),
            (Exit::BadInput, 2),
            (Exit::NotRoot, 3),
            (Exit::NoCaller, 4),
            (Exit::Rejected, 5),
            (Exit::ProbeFailed, 6),
            (Exit::ToolMissing, 7),
            (Exit::AuditFailed, 8),
            (Exit::AuditIncomplete, 9),
        ];
        assert_eq!(cases.map(|(exit, _)| exit), Exit::ALL);
        for (exit, expected) in cases {
            assert_eq!(exit.code(), expected, "{exit:?}");
        }
    }

    #[test]
    fn result_is_the_audited_outcome_or_none_when_no_line_is_written() {
        let cases = [
            (Exit::Ok, Some("ok")),
            (Exit::OpFailed, Some("failed")),
            (Exit::BadInput, Some("refused")),
            (Exit::NotRoot, None),
            (Exit::NoCaller, None),
            (Exit::Rejected, Some("refused")),
            (Exit::ProbeFailed, Some("refused")),
            (Exit::ToolMissing, Some("failed")),
            (Exit::AuditFailed, None),
            (Exit::AuditIncomplete, None),
        ];
        assert_eq!(cases.map(|(exit, _)| exit), Exit::ALL);
        for (exit, expected) in cases {
            assert_eq!(exit.result(), expected, "{exit:?}");
        }
    }
}
