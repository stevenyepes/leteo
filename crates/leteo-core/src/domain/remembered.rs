//! The user's remembered choices about emerald Items, as kept across a
//! restart, and the rule that bounds them.
//!
//! The webview remembers each explicit tick or untick of an emerald Item by
//! its qualified key, `path\0detector\0label` (`src/state/itemKey.ts`). The
//! file that keeps them holds no Safety: whether a remembered choice may seed
//! an Item is decided against the Item's current Safety when a Scan is
//! seeded, never against the file, so an amber Item is never re-ticked from
//! memory (AGENTS.md §2).

use std::collections::HashMap;

/// The version of the remembered-choices file; a file with any other version
/// is read as no choices.
pub const REMEMBERED_CHOICES_SCHEMA_VERSION: u32 = 1;

/// A choice whose Item was last seen longer ago than this, in seconds, is
/// dropped: 90 days.
pub const REMEMBERED_CHOICE_MAX_AGE_SECS: i64 = 90 * 86_400;

/// The most choices kept; past it, those seen least recently are dropped.
pub const MAX_REMEMBERED_CHOICES: usize = 5_000;

/// The longest qualified key kept, in bytes.
pub const MAX_CHOICE_KEY_LEN: usize = 8_192;

/// One remembered choice.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RememberedChoice {
    /// The Item's qualified key, `path\0detector\0label`.
    pub key: String,
    /// True when the user chose to remove the Item, false when they opted out.
    pub chosen: bool,
    /// When the Item was last chosen or last seen in a Scan, in Unix seconds.
    pub seen_at: i64,
}

/// The remembered-choices file: a versioned list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RememberedChoices {
    /// [`REMEMBERED_CHOICES_SCHEMA_VERSION`] when written.
    pub schema_version: u32,
    /// The choices, most recently seen first.
    pub choices: Vec<RememberedChoice>,
}

impl RememberedChoices {
    /// The file for `choices`, bounded by [`prune_choices`] as of `now`.
    pub fn new(choices: Vec<RememberedChoice>, now: i64) -> Self {
        Self {
            schema_version: REMEMBERED_CHOICES_SCHEMA_VERSION,
            choices: prune_choices(choices, now),
        }
    }
}

/// Whether `key` has the shape of a qualified key: three parts split by NUL,
/// a non-empty path first, and at most [`MAX_CHOICE_KEY_LEN`] bytes.
pub fn is_choice_key(key: &str) -> bool {
    key.len() <= MAX_CHOICE_KEY_LEN
        && key.split('\0').count() == 3
        && key.split('\0').next().is_some_and(|path| !path.is_empty())
}

/// Bounds `choices` as of `now`, in Unix seconds.
///
/// Drops a choice whose key is not a qualified key ([`is_choice_key`]) or
/// whose Item was last seen more than [`REMEMBERED_CHOICE_MAX_AGE_SECS`]
/// before `now`. A `seen_at` after `now`, such as from a clock set back, is
/// taken as `now`, so it cannot keep a choice forever. Of two choices with
/// one key, the one seen later wins. At most [`MAX_REMEMBERED_CHOICES`] are
/// kept, the most recently seen. The result is ordered most recently seen
/// first, then by key, so the same choices always write the same file.
pub fn prune_choices(choices: Vec<RememberedChoice>, now: i64) -> Vec<RememberedChoice> {
    let oldest = now.saturating_sub(REMEMBERED_CHOICE_MAX_AGE_SECS);
    let mut by_key: HashMap<String, RememberedChoice> = HashMap::new();
    for mut choice in choices {
        choice.seen_at = choice.seen_at.min(now);
        if choice.seen_at < oldest || !is_choice_key(&choice.key) {
            continue;
        }
        match by_key.get(&choice.key) {
            Some(kept) if kept.seen_at >= choice.seen_at => {}
            _ => {
                by_key.insert(choice.key.clone(), choice);
            }
        }
    }
    let mut kept: Vec<RememberedChoice> = by_key.into_values().collect();
    kept.sort_by(|a, b| b.seen_at.cmp(&a.seen_at).then_with(|| a.key.cmp(&b.key)));
    kept.truncate(MAX_REMEMBERED_CHOICES);
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;

    fn choice(key: &str, chosen: bool, seen_at: i64) -> RememberedChoice {
        RememberedChoice {
            key: key.into(),
            chosen,
            seen_at,
        }
    }

    fn key(n: usize) -> String {
        format!("/home/u/p{n}/target\0cargo-target\0target")
    }

    #[test]
    fn a_qualified_key_has_three_parts_and_a_path() {
        assert!(is_choice_key("/a\0npm-cache\0npm cache"));
        assert!(is_choice_key("/a\0\0"));
        assert!(!is_choice_key("/a"));
        assert!(!is_choice_key("/a\0b"));
        assert!(!is_choice_key("/a\0b\0c\0d"));
        assert!(!is_choice_key("\0b\0c"));
        assert!(!is_choice_key(""));
        let long = format!("/{}\0d\0l", "x".repeat(MAX_CHOICE_KEY_LEN));
        assert!(!is_choice_key(&long));
    }

    #[test]
    fn keeps_choices_seen_within_the_age_and_drops_older_ones() {
        let kept = prune_choices(
            vec![
                choice(&key(1), true, NOW - DAY),
                choice(&key(2), false, NOW - REMEMBERED_CHOICE_MAX_AGE_SECS),
                choice(&key(3), true, NOW - REMEMBERED_CHOICE_MAX_AGE_SECS - 1),
            ],
            NOW,
        );
        assert_eq!(
            kept,
            vec![
                choice(&key(1), true, NOW - DAY),
                choice(&key(2), false, NOW - REMEMBERED_CHOICE_MAX_AGE_SECS),
            ]
        );
    }

    #[test]
    fn drops_a_key_that_is_not_qualified() {
        let kept = prune_choices(vec![choice("/bare/path", true, NOW)], NOW);
        assert!(kept.is_empty());
    }

    #[test]
    fn a_future_seen_at_is_taken_as_now() {
        let kept = prune_choices(vec![choice(&key(1), true, NOW + 365 * DAY)], NOW);
        assert_eq!(kept, vec![choice(&key(1), true, NOW)]);
    }

    #[test]
    fn of_two_choices_with_one_key_the_later_wins() {
        let kept = prune_choices(
            vec![
                choice(&key(1), true, NOW - 2 * DAY),
                choice(&key(1), false, NOW - DAY),
                choice(&key(1), true, NOW - 3 * DAY),
            ],
            NOW,
        );
        assert_eq!(kept, vec![choice(&key(1), false, NOW - DAY)]);
    }

    #[test]
    fn keeps_at_most_the_cap_most_recently_seen() {
        let total = MAX_REMEMBERED_CHOICES + 10;
        let choices = (0..total)
            .map(|n| choice(&key(n), true, NOW - i64::try_from(n).unwrap_or(0)))
            .collect();
        let kept = prune_choices(choices, NOW);
        assert_eq!(kept.len(), MAX_REMEMBERED_CHOICES);
        assert_eq!(kept[0].key, key(0));
        assert_eq!(
            kept[MAX_REMEMBERED_CHOICES - 1].key,
            key(MAX_REMEMBERED_CHOICES - 1)
        );
    }

    #[test]
    fn orders_by_seen_at_then_key() {
        let kept = prune_choices(
            vec![
                choice(&key(2), true, NOW - DAY),
                choice(&key(1), true, NOW - DAY),
                choice(&key(3), false, NOW),
            ],
            NOW,
        );
        let keys: Vec<&str> = kept.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, vec![key(3), key(1), key(2)]);
    }

    #[test]
    fn the_file_is_versioned_camel_case_json() {
        let file = RememberedChoices::new(vec![choice("/a\0d\0l", true, NOW)], NOW);
        let json = serde_json::to_value(&file).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "schemaVersion": REMEMBERED_CHOICES_SCHEMA_VERSION,
                "choices": [{ "key": "/a\u{0}d\u{0}l", "chosen": true, "seenAt": NOW }],
            })
        );
    }
}
