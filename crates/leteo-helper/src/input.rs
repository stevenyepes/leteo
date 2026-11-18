//! Reads the one op the helper runs from stdin, and checks it again as root.
//!
//! The caller sends intent only: one `PrivilegedOp` as JSON, in `leteo-core`'s
//! shape. Nothing here builds a command. A path, an argv or a tool name has no
//! field to arrive in, so it is refused as an unknown field or an invalid name.

use std::ffi::OsString;
use std::io::Read;

use leteo_core::domain::PrivilegedOp;

use crate::Refusal;

/// The most stdin may hold, in bytes. One op is a few hundred bytes; a list of
/// orphans or snapshots stays well under this.
pub const STDIN_MAX_BYTES: u64 = 64 * 1024;

/// Reads the op from `stdin` and checks it again, as root.
///
/// Refuses any argument in `args` with [`Refusal::Arguments`] before reading
/// stdin at all. Reads at most one byte over [`STDIN_MAX_BYTES`], so input over
/// the cap is [`Refusal::TooLarge`] however long it is. The bytes must be one
/// op object and nothing after it but whitespace: deserialising goes through
/// core's `RawPrivilegedOp`, which rejects an unknown op or field and runs
/// `validate()`. `validate()` then runs again here, so the root side checks
/// the op itself rather than trusting that the parser did.
pub(crate) fn read_op(args: &[OsString], stdin: &mut dyn Read) -> Result<PrivilegedOp, Refusal> {
    if !args.is_empty() {
        return Err(Refusal::Arguments);
    }
    let mut bytes = Vec::new();
    stdin
        .take(STDIN_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(Refusal::Unreadable)?;
    if bytes.len() as u64 > STDIN_MAX_BYTES {
        return Err(Refusal::TooLarge);
    }
    let op: PrivilegedOp =
        serde_json::from_slice(&bytes).map_err(|e| Refusal::Invalid(e.to_string()))?;
    if !is_object(&bytes) {
        return Err(Refusal::Invalid("the op is not a JSON object".to_owned()));
    }
    op.validate().map_err(|e| Refusal::Invalid(e.to_string()))?;
    Ok(op)
}

/// Whether the JSON value in `bytes` is an object: its first byte that is not
/// JSON whitespace is `{`.
///
/// serde also deserialises a tagged enum from an array that starts with the
/// tag, such as `["coredump-clean"]`. That is not the documented shape, so it
/// is refused.
fn is_object(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .find(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
        == Some(&b'{')
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::exit::Exit;
    use crate::test_support::CountingReader;

    /// A valid op, for the cases where only something else should refuse.
    const COREDUMP_CLEAN: &str = r#"{"op":"coredump-clean"}"#;

    /// Runs `read_op` with no arguments over `json`.
    fn read(json: &str) -> Result<PrivilegedOp, Refusal> {
        read_op(&[], &mut json.as_bytes())
    }

    /// `json`, padded with trailing spaces to exactly `len` bytes.
    fn padded(json: &str, len: u64) -> String {
        let len = usize::try_from(len).unwrap();
        json.to_owned() + &" ".repeat(len - json.len())
    }

    /// Asserts that each of `cases` is refused as [`Refusal::Invalid`], which
    /// ends the run as [`Exit::BadInput`].
    fn assert_invalid(cases: &[&str]) {
        for case in cases {
            let refusal = read(case).unwrap_err();
            assert!(
                matches!(refusal, Refusal::Invalid(_)),
                "{case:?}: {refusal:?}"
            );
            assert_eq!(refusal.exit(), Exit::BadInput, "{case:?}");
        }
    }

    /// A stdin whose every read fails.
    struct BrokenStdin;

    impl Read for BrokenStdin {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("the pipe broke"))
        }
    }

    #[test]
    fn refuses_any_argument_without_reading_stdin() {
        let cases: [&[&str]; 4] = [&["--help"], &[""], &["-"], &[COREDUMP_CLEAN, "x"]];
        for args in cases {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            let mut stdin = CountingReader::new(COREDUMP_CLEAN);
            let refusal = read_op(&args, &mut stdin).unwrap_err();
            assert!(
                matches!(refusal, Refusal::Arguments),
                "{args:?}: {refusal:?}"
            );
            assert_eq!(refusal.exit(), Exit::BadInput, "{args:?}");
            assert_eq!(stdin.reads, 0, "{args:?}");
        }
    }

    #[test]
    fn accepts_exactly_the_cap_and_refuses_one_byte_more() {
        let at_cap = padded(COREDUMP_CLEAN, STDIN_MAX_BYTES);
        assert_eq!(at_cap.len() as u64, STDIN_MAX_BYTES);
        assert_eq!(read(&at_cap).unwrap(), PrivilegedOp::CoredumpClean);

        let over_cap = padded(COREDUMP_CLEAN, STDIN_MAX_BYTES + 1);
        let refusal = read(&over_cap).unwrap_err();
        assert!(matches!(refusal, Refusal::TooLarge), "{refusal:?}");
        assert_eq!(refusal.exit(), Exit::BadInput);
    }

    #[test]
    fn reads_no_more_than_one_byte_over_the_cap() {
        let mut stdin = CountingReader::new(&padded(COREDUMP_CLEAN, 16 * STDIN_MAX_BYTES));
        let refusal = read_op(&[], &mut stdin).unwrap_err();
        assert!(matches!(refusal, Refusal::TooLarge), "{refusal:?}");
        assert_eq!(stdin.consumed(), STDIN_MAX_BYTES + 1);
    }

    #[test]
    fn refuses_a_stdin_that_cannot_be_read() {
        let refusal = read_op(&[], &mut BrokenStdin).unwrap_err();
        assert!(matches!(refusal, Refusal::Unreadable(_)), "{refusal:?}");
        assert_eq!(refusal.exit(), Exit::BadInput);
    }

    #[test]
    fn refuses_input_that_is_not_json() {
        assert_invalid(&["not json", "", "   \n", r#"{"op":"#]);
    }

    #[test]
    fn refuses_an_unknown_op() {
        assert_invalid(&[
            r#"{"op":"rm-rf"}"#,
            r#"{"op":"quota-enable"}"#,
            r#"{"op":"CoredumpClean"}"#,
            r#"{"op":"coredump_clean"}"#,
            "{}",
        ]);
    }

    #[test]
    fn refuses_an_op_sent_as_an_array() {
        // serde reads a tagged enum from an array that starts with its tag.
        assert_invalid(&[
            r#"["coredump-clean"]"#,
            r#" ["docker-prune",true]"#,
            r#"["snapper-delete","root",[12]]"#,
            r#"["remove-orphans",["libfoo"]]"#,
        ]);
    }

    #[test]
    fn refuses_a_path_like_field() {
        assert_invalid(&[
            r#"{"op":"coredump-clean","path":"/"}"#,
            r#"{"op":"docker-prune","all":true,"path":"/var/lib/docker"}"#,
            r#"{"op":"snapper-delete","config":"../root","ids":[1]}"#,
            r#"{"op":"remove-orphans","packages":["/etc/passwd"]}"#,
        ]);
    }

    #[test]
    fn refuses_a_package_name_starting_with_a_dash() {
        assert_invalid(&[r#"{"op":"remove-orphans","packages":["libfoo","-Rdd"]}"#]);
    }

    #[test]
    fn refuses_trailing_data_after_the_op() {
        assert_invalid(&[
            r#"{"op":"coredump-clean"}{"op":"coredump-clean"}"#,
            r#"{"op":"coredump-clean"} x"#,
        ]);
    }

    #[test]
    fn refuses_a_duplicate_key() {
        assert_invalid(&[r#"{"op":"docker-prune","all":true,"all":false}"#]);
    }

    #[test]
    fn refuses_an_op_that_fails_validate_with_its_reason() {
        let refusal = read(r#"{"op":"snapper-delete","config":"root","ids":[0]}"#).unwrap_err();
        let Refusal::Invalid(message) = &refusal else {
            panic!("{refusal:?}");
        };
        assert!(
            message.contains("snapshot 0 is the live system"),
            "{message}"
        );
        assert_eq!(refusal.exit(), Exit::BadInput);
    }

    #[test]
    fn refuses_snake_case_fields() {
        // The wire shape is camelCase, so the Rust field names do not parse.
        assert_invalid(&[
            r#"{"op":"paccache-trim","keep":2,"keep_uninstalled":1}"#,
            r#"{"op":"journal-vacuum","max_size_bytes":524288000}"#,
        ]);
    }

    #[test]
    fn parses_one_of_each_op() {
        let cases = [
            (
                r#"{"op":"paccache-trim","keep":2,"keepUninstalled":1}"#,
                PrivilegedOp::PaccacheTrim {
                    keep: 2,
                    keep_uninstalled: 1,
                },
            ),
            (
                r#"{"op":"journal-vacuum","maxSizeBytes":524288000}"#,
                PrivilegedOp::JournalVacuum {
                    max_size_bytes: 524_288_000,
                },
            ),
            (
                r#"{"op":"remove-orphans","packages":["libfoo","python-bar"]}"#,
                PrivilegedOp::RemoveOrphans {
                    packages: vec!["libfoo".to_owned(), "python-bar".to_owned()],
                },
            ),
            (
                r#"{"op":"flatpak-uninstall-unused"}"#,
                PrivilegedOp::FlatpakUninstallUnused,
            ),
            (COREDUMP_CLEAN, PrivilegedOp::CoredumpClean),
            (
                r#"{"op":"snapper-delete","config":"root","ids":[12,13]}"#,
                PrivilegedOp::SnapperDelete {
                    config: "root".to_owned(),
                    ids: vec![12, 13],
                },
            ),
            (
                "{\"op\": \"docker-prune\",\n \"all\": true}\n",
                PrivilegedOp::DockerPrune { all: true },
            ),
        ];
        for (json, expected) in cases {
            assert_eq!(read(json).unwrap(), expected, "{json}");
        }
    }

    #[test]
    fn parses_each_query_op() {
        for (json, expected) in [
            (r#"{"op":"snapshot-list"}"#, PrivilegedOp::SnapshotList),
            (r#"{"op":"qgroup-show"}"#, PrivilegedOp::QgroupShow),
        ] {
            assert_eq!(read(json).unwrap(), expected, "{json}");
        }
    }
}
