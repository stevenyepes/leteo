use std::fmt;
use std::str::FromStr;

/// The FNV-1a 64 offset basis.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// The FNV-1a 64 prime.
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// A digest of a [`Plan`](super::Plan)'s ordered Steps: what the user
/// reviewed, so a Run can tell whether the Plan it rebuilt has drifted.
///
/// It detects drift; it is not a tamper seal. It shows and serialises as 16
/// lower-case hex characters, never as a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint(u64);

impl Fingerprint {
    /// Wraps a finished hash.
    pub(crate) fn from_hash(hash: u64) -> Self {
        Self(hash)
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// Why a string is not a [`Fingerprint`]: it is not 16 lower-case hex
/// characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseFingerprintError;

impl fmt::Display for ParseFingerprintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a fingerprint is 16 lower-case hex characters")
    }
}

impl std::error::Error for ParseFingerprintError {}

/// Reads back what [`Display`](fmt::Display) writes: exactly 16 lower-case
/// hex characters.
impl FromStr for Fingerprint {
    type Err = ParseFingerprintError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // `from_str_radix` alone would take a sign, upper case and fewer digits.
        let canonical = s.len() == 16 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !canonical {
            return Err(ParseFingerprintError);
        }
        u64::from_str_radix(s, 16)
            .map(Self)
            .map_err(|_| ParseFingerprintError)
    }
}

impl serde::Serialize for Fingerprint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Reads back what [`Serialize`](serde::Serialize) writes, through
/// [`FromStr`].
impl<'de> serde::Deserialize<'de> for Fingerprint {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// FNV-1a 64 of `bytes`.
pub(crate) fn fnv1a_64(bytes: &[u8]) -> u64 {
    fold(FNV_OFFSET, bytes)
}

/// Continues an FNV-1a 64 hash over `bytes`.
fn fold(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

/// Streams values into an FNV-1a 64 hash. Every string and list is
/// length-prefixed, so adjacent values cannot run into each other.
pub(crate) struct Encoder {
    hash: u64,
}

impl Encoder {
    /// An encoder that has hashed nothing yet.
    pub(crate) fn new() -> Self {
        Self {
            hash: fnv1a_64(&[]),
        }
    }

    /// Hashes `bytes` as they are, with no length prefix.
    fn raw(&mut self, bytes: &[u8]) {
        self.hash = fold(self.hash, bytes);
    }

    /// Hashes one byte.
    pub(crate) fn u8(&mut self, value: u8) {
        self.raw(&[value]);
    }

    /// Hashes a `u64` as its 8 little-endian bytes.
    pub(crate) fn u64(&mut self, value: u64) {
        self.raw(&value.to_le_bytes());
    }

    /// Hashes the length as a `u64`, then the bytes.
    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        self.len(bytes.len());
        self.raw(bytes);
    }

    /// Hashes a string's UTF-8 bytes, length-prefixed.
    pub(crate) fn str(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    /// Hashes a count or a length as a `u64`. A `usize` always fits.
    pub(crate) fn len(&mut self, len: usize) {
        self.u64(u64::try_from(len).unwrap_or(u64::MAX));
    }

    /// The hash of everything written so far.
    pub(crate) fn finish(&self) -> u64 {
        self.hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Category, CleanMethod, Item, ItemId, Plan, Safety, ScanResult, Staleness};
    use std::path::PathBuf;

    fn plan() -> Plan {
        let path = PathBuf::from("/home/ana/a/target");
        let item = Item {
            path: path.clone(),
            category: Category::BuildArtifacts,
            safety: Safety::Regenerates,
            clean: CleanMethod::RemoveTree { path },
            size_bytes: 1024,
            staleness: Staleness::Unknown,
            orphaned: false,
            detector: "test",
            label: "Test",
            recurrence_tip: None,
            note: None,
            owner: None,
            project: None,
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
            agent_worktree: None,
        };
        let scan = ScanResult::new(
            PathBuf::from("/home/ana"),
            vec![PathBuf::from("/"), PathBuf::from("/home")],
            vec![item],
        );
        Plan::from_selection(&scan, &[ItemId(0)], &[]).unwrap()
    }

    #[test]
    fn fnv1a_64_matches_the_reference_vectors() {
        assert_eq!(fnv1a_64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a_64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a_64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn length_prefixing_separates_adjacent_strings() {
        let encode = |parts: &[&str]| {
            let mut encoder = Encoder::new();
            encoder.len(parts.len());
            for part in parts {
                encoder.str(part);
            }
            encoder.finish()
        };
        assert_ne!(encode(&["ab", "c"]), encode(&["a", "bc"]));
        assert_ne!(encode(&["abc"]), encode(&["ab", "c"]));
        assert_eq!(encode(&["ab", "c"]), encode(&["ab", "c"]));
    }

    #[test]
    fn fingerprint_displays_and_serialises_as_sixteen_hex_chars() {
        assert_eq!(Fingerprint(1).to_string(), "0000000000000001");
        assert_eq!(
            Fingerprint(0xdead_beef_0123_abcd).to_string(),
            "deadbeef0123abcd"
        );
        assert_eq!(
            serde_json::to_string(&Fingerprint(1)).unwrap(),
            "\"0000000000000001\""
        );
        let json = serde_json::to_value(Fingerprint(u64::MAX)).unwrap();
        assert_eq!(json, serde_json::Value::String("f".repeat(16)));
    }

    #[test]
    fn a_fingerprint_reads_back_what_it_displays() {
        let fingerprint = plan().fingerprint();
        assert_eq!(fingerprint.to_string().parse(), Ok(fingerprint));
        for hash in [0, 1, 0xdead_beef_0123_abcd, u64::MAX] {
            let fingerprint = Fingerprint(hash);
            assert_eq!(fingerprint.to_string().parse(), Ok(fingerprint));
        }
    }

    #[test]
    fn a_fingerprint_deserialises_from_its_own_serialisation() {
        for hash in [0, 1, 0xdead_beef_0123_abcd, u64::MAX] {
            let fingerprint = Fingerprint(hash);
            let json = serde_json::to_string(&fingerprint).unwrap();
            assert_eq!(
                serde_json::from_str::<Fingerprint>(&json).unwrap(),
                fingerprint
            );
        }
    }

    #[test]
    fn only_sixteen_lower_case_hex_chars_deserialise() {
        for bad in ["\"xyz\"", "\"0123456789abcde\"", "1"] {
            assert!(serde_json::from_str::<Fingerprint>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_sixteen_lower_case_hex_chars_parse() {
        for bad in [
            "",
            "0123456789abcde",
            "0123456789abcdef0",
            "0123456789ABCDEF",
            "0123456789abcdeF",
            "0123456789abcdeg",
            "+123456789abcdef",
            " 123456789abcdef",
            "0x23456789abcdef",
            "é123456789abcde",
        ] {
            assert_eq!(
                bad.parse::<Fingerprint>(),
                Err(ParseFingerprintError),
                "{bad:?}"
            );
        }
        assert_eq!(
            ParseFingerprintError.to_string(),
            "a fingerprint is 16 lower-case hex characters"
        );
    }
}
