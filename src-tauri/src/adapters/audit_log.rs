//! Reads the privileged helper's audit log, one JSON line per helper run.
//!
//! The helper writes the log as root, mode 0644, and keeps one rotated copy,
//! so the app reads both without privilege. This adapter only reads: it never
//! creates, writes or deletes either file. It takes the paths it is given; the
//! command passes the fixed ones, never a path from the webview.
//!
//! A line that cannot be read back — torn, not JSON, another shape — is
//! skipped, never an error, and never logged with its content. Unknown extra
//! keys are ignored, so an additive helper change does not blank the list.

use std::cmp::Reverse;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use leteo_core::domain::AuditEntry;
use serde_json::{Map, Value};

/// The ten keys of an audit line. Each is required, `null` included, so a
/// line missing one is skipped rather than read with a gap.
const KEYS: [&str; 10] = [
    "timestamp",
    "pkexecUid",
    "op",
    "args",
    "argv",
    "statuses",
    "result",
    "exit",
    "durationMs",
    "reason",
];

/// Reads one audit line, or `None` when it cannot be read back.
///
/// The helper writes `args` as a JSON object, or as a string once truncated:
/// `null` stays `None`, a string is kept verbatim, and anything else becomes
/// its compact JSON text. Every other key must have the shape [`AuditEntry`]
/// gives it; unknown extra keys are ignored.
fn parse_line(line: &[u8]) -> Option<AuditEntry> {
    let mut object: Map<String, Value> = serde_json::from_slice(line).ok()?;
    if !KEYS.iter().all(|key| object.contains_key(*key)) {
        return None;
    }
    let args = match object.remove("args") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(s)) => Value::String(s),
        Some(value) => Value::String(value.to_string()),
    };
    object.insert("args".into(), args);
    serde_json::from_value(Value::Object(object)).ok()
}

/// Every entry of the audit log, `rotated` then `current` merged, newest
/// first; on an equal timestamp the line read later comes first. A missing
/// file is empty; a line that cannot be read back is skipped.
///
/// `rotated` is read first, so a rotation landing between the two reads can
/// drop lines from this view but never repeat them.
///
/// # Errors
///
/// Any error opening or reading either file other than its being missing.
pub fn list(current: &Path, rotated: &Path) -> io::Result<Vec<AuditEntry>> {
    let mut entries = Vec::new();
    let mut skipped = 0usize;
    for path in [rotated, current] {
        skipped += read_into(path, &mut entries)?;
    }
    if skipped > 0 {
        eprintln!(
            "[leteo] audit log {}: {skipped} unreadable line(s) skipped",
            current.display()
        );
    }
    // Last read first, so a stable sort keeps it first on an equal timestamp.
    entries.reverse();
    entries.sort_by_key(|entry| Reverse(entry.timestamp));
    Ok(entries)
}

/// Appends the readable lines of `path` to `entries` and returns how many
/// lines were skipped. A missing file adds nothing.
fn read_into(path: &Path, entries: &mut Vec<AuditEntry>) -> io::Result<usize> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut reader = BufReader::new(file);
    let mut skipped = 0usize;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match parse_line(&line) {
            Some(entry) => entries.push(entry),
            None => skipped += 1,
        }
    }
    Ok(skipped)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use leteo_core::domain::AuditResult;
    use serde_json::json;

    use super::*;

    /// A new, empty directory under the temp dir, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "leteo-audit-log-{}-{nanos}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn current(&self) -> PathBuf {
            self.0.join("audit.jsonl")
        }

        fn rotated(&self) -> PathBuf {
            self.0.join("audit.jsonl.1")
        }

        fn list(&self) -> Vec<AuditEntry> {
            list(&self.current(), &self.rotated()).unwrap()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A successful run of `op` at `timestamp`, as the JSON of one audit line.
    fn json_of(op: &str, timestamp: i64) -> Value {
        json!({
            "timestamp": timestamp,
            "pkexecUid": 1000,
            "op": op,
            "args": {},
            "argv": [["/usr/bin/true"]],
            "statuses": [0],
            "result": "ok",
            "exit": 0,
            "durationMs": 5,
            "reason": null,
        })
    }

    fn lines(values: &[Value]) -> String {
        values.iter().map(|value| format!("{value}\n")).collect()
    }

    fn ops(entries: &[AuditEntry]) -> Vec<&str> {
        entries
            .iter()
            .map(|entry| entry.op.as_deref().unwrap_or("-"))
            .collect()
    }

    /// The only entry of a current file holding just `line`.
    fn only_entry(line: &str) -> AuditEntry {
        let scratch = Scratch::new();
        fs::write(scratch.current(), format!("{line}\n")).unwrap();
        let mut entries = scratch.list();
        assert_eq!(entries.len(), 1, "{line}");
        entries.remove(0)
    }

    #[test]
    fn list_of_missing_files_is_empty() {
        let scratch = Scratch::new();
        assert_eq!(scratch.list(), Vec::new());
        assert!(!scratch.current().exists());
        assert!(!scratch.rotated().exists());
    }

    #[test]
    fn list_reads_the_rotated_file_when_the_current_one_is_missing() {
        let scratch = Scratch::new();
        fs::write(
            scratch.rotated(),
            lines(&[json_of("old", 10), json_of("older", 5)]),
        )
        .unwrap();
        assert_eq!(ops(&scratch.list()), ["old", "older"]);
    }

    #[test]
    fn list_skips_malformed_lines_and_returns_the_valid_ones() {
        let scratch = Scratch::new();
        let truncated = json_of("cut", 15).to_string();
        let mut no_exit = json_of("no-exit", 25);
        no_exit.as_object_mut().unwrap().remove("exit");
        let mut no_reason = json_of("no-reason", 26);
        no_reason.as_object_mut().unwrap().remove("reason");
        let mut unknown_result = json_of("unknown-result", 30);
        unknown_result["result"] = json!("skipped");
        let mut extra_key = json_of("extra-key", 35);
        extra_key["bytesFreed"] = json!(42);
        let body = [
            json_of("first", 10).to_string(),
            "not json at all".to_string(),
            truncated[..truncated.len() / 2].to_string(),
            "   \t ".to_string(),
            no_exit.to_string(),
            String::new(),
            no_reason.to_string(),
            unknown_result.to_string(),
            extra_key.to_string(),
            json_of("last", 40).to_string(),
        ]
        .join("\n");
        fs::write(scratch.current(), body).unwrap();
        assert_eq!(ops(&scratch.list()), ["last", "extra-key", "first"]);
    }

    #[test]
    fn list_parses_the_helpers_documented_run_line() {
        // The line pinned by the helper's own test in `leteo-helper/src/audit.rs`.
        let line = json!({
            "timestamp": 1_791_300_000,
            "pkexecUid": 1000,
            "op": "paccache-trim",
            "args": {"keep": 1, "keepUninstalled": 0},
            "argv": [
                ["/usr/bin/paccache", "-r", "-k", "1"],
                ["/usr/bin/paccache", "-r", "-u", "-k", "0"],
            ],
            "statuses": [0, 0],
            "result": "ok",
            "exit": 0,
            "durationMs": 1834,
            "reason": null,
        });
        assert_eq!(
            only_entry(&line.to_string()),
            AuditEntry {
                timestamp: 1_791_300_000,
                pkexec_uid: 1000,
                op: Some("paccache-trim".into()),
                args: Some(r#"{"keep":1,"keepUninstalled":0}"#.into()),
                argv: Some(vec![
                    vec![
                        "/usr/bin/paccache".into(),
                        "-r".into(),
                        "-k".into(),
                        "1".into(),
                    ],
                    vec![
                        "/usr/bin/paccache".into(),
                        "-r".into(),
                        "-u".into(),
                        "-k".into(),
                        "0".into(),
                    ],
                ]),
                statuses: vec![Some(0), Some(0)],
                result: AuditResult::Ok,
                exit: 0,
                duration_ms: 1834,
                reason: None,
            }
        );
    }

    #[test]
    fn list_parses_a_failed_line_with_a_signal_status() {
        let entry = only_entry(
            r#"{"timestamp":1791300100,"pkexecUid":1000,"op":"coredump-clean","args":{},"argv":[["/usr/bin/coredumpctl","--quiet"],["/usr/bin/true"]],"statuses":[0,null],"result":"failed","exit":3,"durationMs":40,"reason":"killed by signal 9"}"#,
        );
        assert_eq!(entry.result, AuditResult::Failed);
        assert_eq!(entry.statuses, vec![Some(0), None]);
        assert_eq!(entry.exit, 3);
        assert_eq!(entry.args.as_deref(), Some("{}"));
        assert_eq!(entry.reason.as_deref(), Some("killed by signal 9"));
    }

    #[test]
    fn list_parses_a_refusal_with_no_argv() {
        let entry = only_entry(
            r#"{"timestamp":1791300200,"pkexecUid":1000,"op":"journal-vacuum","args":{"maxBytes":0},"argv":null,"statuses":[],"result":"refused","exit":2,"durationMs":1,"reason":"maxBytes is below the floor"}"#,
        );
        assert_eq!(entry.result, AuditResult::Refused);
        assert_eq!(entry.argv, None);
        assert_eq!(entry.statuses, Vec::new());
        assert_eq!(entry.args.as_deref(), Some(r#"{"maxBytes":0}"#));
        assert_eq!(entry.reason.as_deref(), Some("maxBytes is below the floor"));
    }

    #[test]
    fn list_parses_unparsed_input_with_null_op_and_args() {
        let entry = only_entry(
            r#"{"timestamp":1791300300,"pkexecUid":1000,"op":null,"args":null,"argv":null,"statuses":[],"result":"refused","exit":2,"durationMs":0,"reason":"input is not a known op"}"#,
        );
        assert_eq!(entry.op, None);
        assert_eq!(entry.args, None);
        assert_eq!(entry.argv, None);
        assert_eq!(entry.result, AuditResult::Refused);
    }

    #[test]
    fn list_keeps_truncated_string_args_verbatim() {
        let args = r#"{"op":"paccache-trim","keep":"aaaa…(truncated)"#;
        let line = json!({
            "timestamp": 1_791_300_400,
            "pkexecUid": 1000,
            "op": null,
            "args": args,
            "argv": null,
            "statuses": [],
            "result": "refused",
            "exit": 2,
            "durationMs": 0,
            "reason": "input is too long",
        });
        let entry = only_entry(&line.to_string());
        assert_eq!(entry.args.as_deref(), Some(args));
        assert!(entry.args.unwrap().ends_with("…(truncated)"));
    }

    #[test]
    fn list_merges_both_files_newest_first() {
        let scratch = Scratch::new();
        fs::write(
            scratch.rotated(),
            lines(&[
                json_of("rotated-10", 10),
                json_of("rotated-30", 30),
                json_of("rotated-50", 50),
            ]),
        )
        .unwrap();
        fs::write(
            scratch.current(),
            lines(&[
                json_of("current-50", 50),
                json_of("current-20", 20),
                json_of("current-60", 60),
                json_of("current-60-later", 60),
            ]),
        )
        .unwrap();
        assert_eq!(
            ops(&scratch.list()),
            [
                "current-60-later",
                "current-60",
                "current-50",
                "rotated-50",
                "rotated-30",
                "current-20",
                "rotated-10",
            ]
        );
    }
}
