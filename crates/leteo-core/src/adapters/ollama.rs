//! The parser for `ollama list`: the models the running Ollama server holds,
//! with their sizes, and where each model's manifest sits under the models
//! directory.
//!
//! The [ollama detector](crate::detectors::ollama::DETECTOR) probes it.
//! `ollama list` prints a table padded with spaces: a `NAME ID SIZE MODIFIED`
//! header, then one row per model. A size such as `4.7 GB` holds one space and
//! a time such as `3 weeks ago` several, so columns are split on runs of two
//! or more spaces. Sizes are written by Ollama's `format.HumanBytes`, in
//! decimal units (D227). A cloud model, such as `deepseek-v3.1:671b-cloud`,
//! keeps no weights on disk and prints `-` for its SIZE; it holds no space to
//! reclaim, so its row is skipped.

use std::fmt;
use std::path::{Path, PathBuf};

/// The SIZE `ollama list` prints for a cloud model, which has no local weights.
const CLOUD_SIZE: &str = "-";

/// The header `ollama list` prints first, column by column.
const HEADER: [&str; 4] = ["NAME", "ID", "SIZE", "MODIFIED"];

/// The registry a model name without a host comes from.
const DEFAULT_HOST: &str = "registry.ollama.ai";

/// The namespace a model name without one is in.
const DEFAULT_NAMESPACE: &str = "library";

/// The tag a model name without one has.
const DEFAULT_TAG: &str = "latest";

/// One row of `ollama list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    /// The model's name as listed, such as `llama3.2:latest`.
    pub name: String,
    /// Its size in bytes, as the SIZE column rounds it.
    pub size_bytes: u64,
}

/// Why `ollama list` output did not parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseReason {
    /// The first non-blank line is not the `NAME ID SIZE MODIFIED` header.
    NoHeader,
    /// A row does not split into exactly 4 columns.
    Columns {
        /// How many it splits into.
        found: usize,
    },
    /// A row's SIZE is not one [`parse_size`] reads.
    Size,
}

/// Output that does not parse, e.g. `ollama list line 3: expected 4 columns,
/// found 2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseError {
    /// The 1-based line of the output.
    pub line: usize,
    /// What is wrong with it.
    pub reason: ParseReason,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ollama list line {}: ", self.line)?;
        match self.reason {
            ParseReason::NoHeader => write!(f, "expected the NAME ID SIZE MODIFIED header"),
            ParseReason::Columns { found } => write!(f, "expected 4 columns, found {found}"),
            ParseReason::Size => write!(f, "the size does not parse"),
        }
    }
}

impl std::error::Error for ParseError {}

/// The models `ollama list` printed, in output order.
///
/// The first non-blank line must be the header; blank lines are skipped, so
/// the header alone gives no models. A cloud model's row, whose SIZE is `-`,
/// is skipped. A row that does not split into exactly 4 columns, or whose
/// SIZE does not parse, is an error.
pub fn parse_list(stdout: &str) -> Result<Vec<Model>, ParseError> {
    let mut lines = stdout
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line))
        .filter(|(_, line)| !line.trim().is_empty());
    match lines.next() {
        Some((_, header)) if columns(header) == HEADER => {}
        Some((line, _)) => {
            return Err(ParseError {
                line,
                reason: ParseReason::NoHeader,
            })
        }
        None => {
            return Err(ParseError {
                line: 1,
                reason: ParseReason::NoHeader,
            })
        }
    }
    lines
        .filter_map(|(line, text)| {
            let fields = columns(text);
            let [name, _id, size, _modified] = fields[..] else {
                return Some(Err(ParseError {
                    line,
                    reason: ParseReason::Columns {
                        found: fields.len(),
                    },
                }));
            };
            if size == CLOUD_SIZE {
                return None;
            }
            Some(
                parse_size(size)
                    .map(|size_bytes| Model {
                        name: name.to_string(),
                        size_bytes,
                    })
                    .ok_or(ParseError {
                        line,
                        reason: ParseReason::Size,
                    }),
            )
        })
        .collect()
}

/// `line` split on runs of two or more spaces, or on tabs, trimmed.
fn columns(line: &str) -> Vec<&str> {
    line.trim()
        .split("  ")
        .flat_map(|part| part.split('\t'))
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

/// The decimal units Ollama's `format.HumanBytes` writes, and their power of
/// 1000.
const UNITS: [(&str, u32); 5] = [("B", 0), ("KB", 1), ("MB", 2), ("GB", 3), ("TB", 4)];

/// The bytes in one size as Ollama's `format.HumanBytes` writes it, such as
/// `4.7 GB`, `274 MB` or `512 B`.
///
/// The value is `digits[.digits]`, then one space, then a decimal unit from
/// `B` to `TB` (1 KB = 1000 bytes), matched case-sensitively. It is computed
/// in integers and truncated to whole bytes; Ollama rounds to one decimal, so
/// the result is only as close as that. Anything else, or a value too large
/// for a `u64`, is `None`.
pub fn parse_size(s: &str) -> Option<u64> {
    let (mantissa, unit) = s.trim().split_once(' ')?;
    let power = UNITS
        .iter()
        .find(|(name, _)| *name == unit)
        .map(|&(_, power)| power)?;
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty()
        || (mantissa.len() > whole.len() && fraction.is_empty())
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    // `whole.fraction` is `digits / 10^k`, `k` the fraction's length, so the
    // product is exact before the one division.
    let mut digits: u128 = 0;
    for b in whole.bytes().chain(fraction.bytes()) {
        digits = digits.checked_mul(10)?.checked_add(u128::from(b - b'0'))?;
    }
    let scale = 10u128.checked_pow(u32::try_from(fraction.len()).ok()?)?;
    let bytes = digits.checked_mul(1000u128.pow(power))? / scale;
    u64::try_from(bytes).ok()
}

/// Where the manifest of the model `name` sits under `models`, Ollama's
/// models directory: `manifests/<host>/<namespace>/<model>/<tag>`.
///
/// `name` is `[[host/]namespace/]model[:tag]`, the tag taken after the last
/// `:` of the last `/`-separated part, so a host may hold a port. A missing
/// host is `registry.ollama.ai`, a missing namespace `library`, a missing tag
/// `latest`. A name with more than three parts, or an empty, `.` or `..`
/// part, has no manifest path.
pub fn manifest_path(models: &Path, name: &str) -> Option<PathBuf> {
    let (repo, tag) = match name.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => (repo, tag),
        _ => (name, DEFAULT_TAG),
    };
    let parts: Vec<&str> = repo.split('/').collect();
    let (host, namespace, model) = match parts[..] {
        [model] => (DEFAULT_HOST, DEFAULT_NAMESPACE, model),
        [namespace, model] => (DEFAULT_HOST, namespace, model),
        [host, namespace, model] => (host, namespace, model),
        _ => return None,
    };
    let usable =
        |part: &str| !part.is_empty() && part != "." && part != ".." && !part.contains('\0');
    [host, namespace, model, tag]
        .iter()
        .all(|part| usable(part))
        .then(|| {
            models
                .join("manifests")
                .join(host)
                .join(namespace)
                .join(model)
                .join(tag)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = include_str!("fixtures/ollama-list.txt");
    const EMPTY: &str = include_str!("fixtures/ollama-list-empty.txt");

    fn model(name: &str, size_bytes: u64) -> Model {
        Model {
            name: name.to_string(),
            size_bytes,
        }
    }

    #[test]
    fn the_fixture_gives_each_model_with_its_size() {
        assert_eq!(
            parse_list(LIST),
            Ok(vec![
                model("llama3.2:latest", 2_000_000_000),
                model("qwen2.5-coder:32b", 19_000_000_000),
                model("user/model:7b", 4_700_000_000),
                model("hf.co/bartowski/Llama-3.2-1B-GGUF:Q4_K_M", 807_000_000),
                model("nomic-embed-text:latest", 274_000_000),
            ])
        );
    }

    #[test]
    fn the_header_alone_gives_no_models() {
        assert_eq!(parse_list(EMPTY), Ok(vec![]));
        assert_eq!(parse_list("\nNAME  ID  SIZE  MODIFIED\n\n"), Ok(vec![]));
    }

    #[test]
    fn a_cloud_model_is_skipped() {
        let stdout = "NAME                        ID              SIZE      MODIFIED\n\
            llama3.2:latest             a80c4f17acd5    2.0 GB    11 months ago\n\
            deepseek-v3.1:671b-cloud    d3749919e45f    -         11 months ago\n\
            gpt-oss:20b                 17052f91a42e    13 GB     11 months ago\n";
        assert_eq!(
            parse_list(stdout),
            Ok(vec![
                model("llama3.2:latest", 2_000_000_000),
                model("gpt-oss:20b", 13_000_000_000),
            ])
        );
    }

    #[test]
    fn a_missing_header_is_an_error() {
        for (stdout, line) in [
            ("", 1),
            ("\n", 1),
            (
                "llama3.2:latest    a80c4f17acd5    2.0 GB    3 weeks ago\n",
                1,
            ),
            ("\nNAME  ID  SIZE\n", 2),
        ] {
            assert_eq!(
                parse_list(stdout),
                Err(ParseError {
                    line,
                    reason: ParseReason::NoHeader
                }),
                "{stdout:?}"
            );
        }
    }

    #[test]
    fn a_short_row_or_a_bad_size_is_an_error() {
        let header = "NAME    ID    SIZE    MODIFIED\n";
        assert_eq!(
            parse_list(&format!("{header}llama3.2:latest    a80c4f17acd5\n")),
            Err(ParseError {
                line: 2,
                reason: ParseReason::Columns { found: 2 }
            })
        );
        assert_eq!(
            parse_list(&format!("{header}a    b    big    now\n")),
            Err(ParseError {
                line: 2,
                reason: ParseReason::Size
            })
        );
        assert_eq!(
            ParseError {
                line: 3,
                reason: ParseReason::Columns { found: 2 }
            }
            .to_string(),
            "ollama list line 3: expected 4 columns, found 2"
        );
    }

    #[test]
    fn sizes_are_decimal_and_truncated() {
        let cases = [
            ("0 B", Some(0)),
            ("512 B", Some(512)),
            ("1.5 KB", Some(1_500)),
            ("274 MB", Some(274_000_000)),
            ("4.7 GB", Some(4_700_000_000)),
            ("19 GB", Some(19_000_000_000)),
            ("1.2 TB", Some(1_200_000_000_000)),
            (" 2.0 GB ", Some(2_000_000_000)),
        ];
        for (size, expected) in cases {
            assert_eq!(parse_size(size), expected, "{size:?}");
        }
    }

    #[test]
    fn other_sizes_do_not_parse() {
        for size in [
            "",
            "4.7",
            "GB",
            "4.7GB",
            "4.7 gb",
            "4.7 GiB",
            "4.7 kB",
            "4.7  GB",
            "4. GB",
            ".5 GB",
            "-1 GB",
            "1.1.1 GB",
            "1 PB",
            "4,7 GB",
            "99999999999 TB",
        ] {
            assert_eq!(parse_size(size), None, "{size:?}");
        }
    }

    #[test]
    fn a_manifest_path_fills_in_the_default_host_namespace_and_tag() {
        let models = Path::new("/home/ana/.ollama/models");
        let at = |rel: &str| Some(models.join("manifests").join(rel));
        let cases = [
            (
                "llama3.2:latest",
                at("registry.ollama.ai/library/llama3.2/latest"),
            ),
            ("llama3.2", at("registry.ollama.ai/library/llama3.2/latest")),
            ("user/model:7b", at("registry.ollama.ai/user/model/7b")),
            (
                "hf.co/bartowski/Llama-3.2-1B-GGUF:Q4_K_M",
                at("hf.co/bartowski/Llama-3.2-1B-GGUF/Q4_K_M"),
            ),
            (
                "localhost:5000/team/model",
                at("localhost:5000/team/model/latest"),
            ),
        ];
        for (name, expected) in cases {
            assert_eq!(manifest_path(models, name), expected, "{name}");
        }
    }

    #[test]
    fn a_name_that_cannot_be_a_manifest_has_no_path() {
        let models = Path::new("/home/ana/.ollama/models");
        for name in [
            "",
            ":latest",
            "model:",
            "a/b/c/d:tag",
            "../model:tag",
            "user/..:tag",
            "user//model",
            "model:..",
        ] {
            assert_eq!(manifest_path(models, name), None, "{name:?}");
        }
    }
}
