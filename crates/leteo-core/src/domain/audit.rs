/// How a helper run ended, as its audit line's `result` records it.
///
/// No catch-all: a line with any other value fails to parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuditResult {
    /// Every command the op built ran and exited 0.
    Ok,
    /// The op ran, and a command failed or was killed.
    Failed,
    /// The helper refused the op before running anything.
    Refused,
}

/// One line of the helper's audit log, as the app shows it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    /// When the helper run started, in Unix seconds.
    pub timestamp: i64,
    /// The uid pkexec reported for the caller: attribution, not authentication.
    pub pkexec_uid: u32,
    /// The op's kebab-case name; `None` when the input did not parse.
    pub op: Option<String>,
    /// The op's arguments as compact JSON text, or the helper's truncated
    /// string verbatim.
    pub args: Option<String>,
    /// Every command the op built, one argv each; `None` for a refusal.
    pub argv: Option<Vec<Vec<String>>>,
    /// One exit status per argv started; `None` = killed by a signal.
    pub statuses: Vec<Option<i32>>,
    /// How the helper run ended.
    pub result: AuditResult,
    /// The helper's own exit code, 0 to 9 (D42).
    pub exit: i32,
    /// How long the helper run took, in milliseconds.
    pub duration_ms: u64,
    /// Why it failed or was refused; `None` when it succeeded.
    pub reason: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(result: AuditResult) -> AuditEntry {
        AuditEntry {
            timestamp: 1_791_300_000,
            pkexec_uid: 1000,
            op: Some("paccache-trim".into()),
            args: Some(r#"{"keep":1,"keepUninstalled":0}"#.into()),
            argv: Some(vec![vec![
                "/usr/bin/paccache".into(),
                "-r".into(),
                "-k".into(),
                "1".into(),
            ]]),
            statuses: vec![Some(0), None],
            result,
            exit: 0,
            duration_ms: 1834,
            reason: None,
        }
    }

    #[test]
    fn an_entry_serialises_with_camel_case_keys() {
        let value = serde_json::to_value(entry(AuditResult::Ok)).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "timestamp": 1_791_300_000,
                "pkexecUid": 1000,
                "op": "paccache-trim",
                "args": r#"{"keep":1,"keepUninstalled":0}"#,
                "argv": [["/usr/bin/paccache", "-r", "-k", "1"]],
                "statuses": [0, null],
                "result": "ok",
                "exit": 0,
                "durationMs": 1834,
                "reason": null,
            })
        );
    }

    #[test]
    fn a_result_serialises_as_kebab_case_and_nothing_else_reads() {
        for (result, text) in [
            (AuditResult::Ok, "\"ok\""),
            (AuditResult::Failed, "\"failed\""),
            (AuditResult::Refused, "\"refused\""),
        ] {
            assert_eq!(serde_json::to_string(&result).unwrap(), text);
            assert_eq!(serde_json::from_str::<AuditResult>(text).unwrap(), result);
        }
        assert!(serde_json::from_str::<AuditResult>("\"skipped\"").is_err());
        assert!(serde_json::from_str::<AuditResult>("\"Ok\"").is_err());
    }

    #[test]
    fn an_entry_round_trips_through_json() {
        let entry = entry(AuditResult::Failed);
        let line = serde_json::to_string(&entry).unwrap();
        assert_eq!(serde_json::from_str::<AuditEntry>(&line).unwrap(), entry);
    }
}
