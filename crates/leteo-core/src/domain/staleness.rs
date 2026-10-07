/// When an Item was last put to use, as far as its evidence can tell.
///
/// Times are Unix seconds. There is deliberately no access-time variant.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Staleness {
    /// The modification time of a named evidence file.
    EvidenceMtime {
        /// The evidence file or directory the time was read from.
        file: String,
        /// Its modification time, in Unix seconds.
        at: i64,
    },
    /// A timestamp parsed from file content.
    Explicit {
        /// The parsed time, in Unix seconds.
        at: i64,
    },
    /// No evidence of when the Item was last used.
    Unknown,
}

impl Staleness {
    /// Seconds elapsed between the evidence and `now`, or `None` when
    /// [`Staleness::Unknown`]. A timestamp ahead of `now` counts as zero.
    pub fn age_secs(&self, now: i64) -> Option<u64> {
        let at = match self {
            Self::EvidenceMtime { at, .. } | Self::Explicit { at } => *at,
            Self::Unknown => return None,
        };
        Some(u64::try_from(now.saturating_sub(at)).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn age_is_none_when_unknown() {
        assert_eq!(Staleness::Unknown.age_secs(1_000), None);
    }

    #[test]
    fn age_saturates_when_the_timestamp_is_ahead_of_now() {
        let s = Staleness::Explicit { at: 2_000 };
        assert_eq!(s.age_secs(1_000), Some(0));
    }

    #[test]
    fn age_counts_seconds_since_the_timestamp() {
        let s = Staleness::EvidenceMtime {
            file: "CACHEDIR.TAG".into(),
            at: 1_000,
        };
        assert_eq!(s.age_secs(4_600), Some(3_600));
        assert_eq!(Staleness::Explicit { at: 1_000 }.age_secs(1_060), Some(60));
    }

    #[test]
    fn serialises_with_kebab_case_kind_tags() {
        let cases = [
            (
                Staleness::EvidenceMtime {
                    file: "CACHEDIR.TAG".into(),
                    at: 1_000,
                },
                r#"{"kind":"evidence-mtime","file":"CACHEDIR.TAG","at":1000}"#,
            ),
            (
                Staleness::Explicit { at: 1_000 },
                r#"{"kind":"explicit","at":1000}"#,
            ),
            (Staleness::Unknown, r#"{"kind":"unknown"}"#),
        ];
        for (staleness, json) in cases {
            assert_eq!(serde_json::to_string(&staleness).unwrap(), json);
        }
    }
}
