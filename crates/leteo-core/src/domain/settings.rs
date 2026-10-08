use std::fmt;
use std::path::{Component, Path, PathBuf};

/// User preferences that shape what is pre-selected and what is protected.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Days without use after which a regenerable Item counts as stale.
    pub stale_after_days: u32,
    /// Patterns for directories holding agent checkouts, matched by [`matches_root`].
    pub agent_checkout_roots: Vec<String>,
    /// Hours after which a cached Scan is shown as stale. Unrelated to
    /// [`stale_after_days`](Settings::stale_after_days), which governs Items.
    pub scan_stale_after_hours: u32,
    /// Paths never deleted, whatever a detector finds inside. Absolute and
    /// normalised; see [`Settings::add_protected_path`] and, for a file
    /// edited by hand, [`Settings::checked_protected_paths`].
    pub protected_paths: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            stale_after_days: 14,
            agent_checkout_roots: vec!["~/Projects/Agentic/projects/*/repos/*".to_string()],
            scan_stale_after_hours: 24,
            protected_paths: Vec::new(),
        }
    }
}

impl Settings {
    /// [`scan_stale_after_hours`](Settings::scan_stale_after_hours) in seconds.
    pub fn scan_stale_after_secs(&self) -> u64 {
        u64::from(self.scan_stale_after_hours) * 3600
    }

    /// Whether `path` is, or lies below, any of the
    /// [`agent_checkout_roots`](Settings::agent_checkout_roots).
    pub fn is_agent_checkout(&self, path: &Path, home: &Path) -> bool {
        self.agent_checkout_roots
            .iter()
            .any(|root| matches_root(root, path, home))
    }

    /// Validates and normalises `raw`, then appends it to
    /// [`protected_paths`](Settings::protected_paths). Returns the stored entry.
    ///
    /// Surrounding whitespace, a trailing `/`, repeated `/` and `.` components
    /// are dropped. The entry must be absolute (`~` is not expanded), must not
    /// contain `..` and must not already be listed. The check is lexical only.
    pub fn add_protected_path(&mut self, raw: &str) -> Result<PathBuf, ProtectedPathError> {
        let entry = normalise(raw)?;
        if entry.components().next() != Some(Component::RootDir) {
            return Err(ProtectedPathError::Relative);
        }
        if entry.components().any(|c| c == Component::ParentDir) {
            return Err(ProtectedPathError::ParentDir);
        }
        if self.protected_paths.contains(&entry) {
            return Err(ProtectedPathError::Duplicate(entry));
        }
        self.protected_paths.push(entry.clone());
        Ok(entry)
    }

    /// Removes the entry of [`protected_paths`](Settings::protected_paths)
    /// equal to `raw`, after the same normalisation as
    /// [`add_protected_path`](Settings::add_protected_path).
    pub fn remove_protected_path(&mut self, raw: &str) -> Result<(), ProtectedPathError> {
        let entry = normalise(raw)?;
        let before = self.protected_paths.len();
        self.protected_paths.retain(|p| *p != entry);
        if self.protected_paths.len() == before {
            return Err(ProtectedPathError::NotListed(entry));
        }
        Ok(())
    }

    /// Checks [`protected_paths`](Settings::protected_paths) as read from a
    /// file the user may have edited by hand, and returns the settings with
    /// every entry normalised.
    ///
    /// Each entry is rebuilt from its components, so a trailing `/`, repeated
    /// `/` and `.` components are dropped, as in
    /// [`add_protected_path`](Settings::add_protected_path). Entries that
    /// normalise to the same path are collapsed into the first. Whitespace is
    /// kept, since a stored entry is a path, not typed input.
    ///
    /// # Errors
    ///
    /// The first entry that is empty, not absolute, or contains `..`, as
    /// [`ProtectedPathError::StoredEmpty`],
    /// [`StoredRelative`](ProtectedPathError::StoredRelative) or
    /// [`StoredParentDir`](ProtectedPathError::StoredParentDir).
    pub fn checked_protected_paths(mut self) -> Result<Self, ProtectedPathError> {
        let mut checked: Vec<PathBuf> = Vec::with_capacity(self.protected_paths.len());
        for stored in &self.protected_paths {
            let entry: PathBuf = stored.components().collect();
            if entry.as_os_str().is_empty() {
                return Err(ProtectedPathError::StoredEmpty);
            }
            if entry.components().next() != Some(Component::RootDir) {
                return Err(ProtectedPathError::StoredRelative(stored.clone()));
            }
            if entry.components().any(|c| c == Component::ParentDir) {
                return Err(ProtectedPathError::StoredParentDir(stored.clone()));
            }
            if !checked.contains(&entry) {
                checked.push(entry);
            }
        }
        self.protected_paths = checked;
        Ok(self)
    }
}

/// Why a protected entry was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtectedPathError {
    /// Nothing but whitespace was given.
    Empty,
    /// The path does not start at `/`.
    Relative,
    /// The path contains a `..` component.
    ParentDir,
    /// The normalised path is already listed.
    Duplicate(PathBuf),
    /// The normalised path is not listed, so there is nothing to remove.
    NotListed(PathBuf),
    /// A stored entry is empty.
    StoredEmpty,
    /// A stored entry, as written, does not start at `/`.
    StoredRelative(PathBuf),
    /// A stored entry, as written, contains a `..` component.
    StoredParentDir(PathBuf),
}

impl fmt::Display for ProtectedPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("type a path"),
            Self::Relative => f.write_str("type an absolute path"),
            Self::ParentDir => f.write_str("a protected path cannot contain .."),
            Self::Duplicate(path) => write!(f, "{} is already protected", path.display()),
            Self::NotListed(path) => write!(f, "{} is not a protected path", path.display()),
            Self::StoredEmpty => f.write_str("a protected path is empty"),
            Self::StoredRelative(path) => {
                write!(f, "protected path {} is not absolute", path.display())
            }
            Self::StoredParentDir(path) => {
                write!(f, "protected path {} contains ..", path.display())
            }
        }
    }
}

impl std::error::Error for ProtectedPathError {}

/// Trims `raw` and rebuilds it from its components, which drops a trailing
/// `/`, repeated `/` and `.` components.
fn normalise(raw: &str) -> Result<PathBuf, ProtectedPathError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ProtectedPathError::Empty);
    }
    Ok(Path::new(trimmed).components().collect())
}

/// Whether `path` equals, lies below, or holds an entry of `list`.
///
/// This is [`protecting_entry`]`.is_some()`, the same predicate the Scan and
/// the Run's preflight use (D137), so `/home/u` is protected when
/// `/home/u/work` is listed. The comparison is component by component, so
/// `/home/u/workbench` is not under `/home/u/work`. No filesystem access.
pub fn is_protected(path: &Path, list: &[PathBuf]) -> bool {
    protecting_entry(path, list).is_some()
}

/// The first entry of `list` that `path` equals, lies below, or holds.
///
/// Holding matters because removing a directory removes every protected entry
/// inside it. The comparison is component by component, with no filesystem
/// access.
pub fn protecting_entry<'a>(path: &Path, list: &'a [PathBuf]) -> Option<&'a PathBuf> {
    list.iter()
        .find(|entry| path.starts_with(entry) || entry.starts_with(path))
}

/// Whether `path` equals, or lies below, a directory matched by `pattern`.
///
/// The comparison is component by component, with no filesystem access: a
/// leading `~` component expands to `home`, a component that is exactly `*`
/// matches any single component, and every other component must match
/// literally. `**` and partial wildcards such as `foo*` are not supported and
/// match only themselves. A trailing slash makes no difference. An empty
/// pattern, or a path containing `..`, never matches.
pub fn matches_root(pattern: &str, path: &Path, home: &Path) -> bool {
    let mut wanted = Path::new(pattern).components().peekable();
    let mut expanded = Vec::new();
    if wanted.peek() == Some(&Component::Normal("~".as_ref())) {
        wanted.next();
        expanded.extend(home.components());
    }
    expanded.extend(wanted);
    if expanded.is_empty() || path.components().any(|c| c == Component::ParentDir) {
        return false;
    }

    let mut actual = path.components();
    expanded.iter().all(|want| match actual.next() {
        Some(Component::Normal(_)) if want.as_os_str() == "*" => true,
        Some(got) => got == *want,
        None => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "~/Projects/Agentic/projects/*/repos/*";

    fn home() -> &'static Path {
        Path::new("/home/ana")
    }

    #[test]
    fn defaults_are_14_days_24_hours_and_the_agent_checkout_root() {
        let s = Settings::default();
        assert_eq!(s.stale_after_days, 14);
        assert_eq!(s.agent_checkout_roots, vec![ROOT.to_string()]);
        assert_eq!(s.scan_stale_after_hours, 24);
        assert!(s.protected_paths.is_empty());
    }

    #[test]
    fn scan_stale_after_secs_converts_hours_to_seconds() {
        assert_eq!(Settings::default().scan_stale_after_secs(), 86_400);
        let one_hour = Settings {
            scan_stale_after_hours: 1,
            ..Settings::default()
        };
        assert_eq!(one_hour.scan_stale_after_secs(), 3_600);
    }

    #[test]
    fn serde_round_trips_the_defaults_with_camel_case_fields() {
        let json = serde_json::to_string(&Settings::default()).unwrap();
        assert_eq!(
            json,
            format!(
                r#"{{"staleAfterDays":14,"agentCheckoutRoots":["{ROOT}"],"scanStaleAfterHours":24,"protectedPaths":[]}}"#
            )
        );
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Settings::default());
    }

    #[test]
    fn matches_a_checkout_root() {
        let path = Path::new("/home/ana/Projects/Agentic/projects/p1/repos/leteo");
        assert!(matches_root(ROOT, path, home()));
        assert!(Settings::default().is_agent_checkout(path, home()));
    }

    #[test]
    fn matches_a_path_below_a_checkout_root() {
        let path = Path::new("/home/ana/Projects/Agentic/projects/p1/repos/leteo/target/debug");
        assert!(matches_root(ROOT, path, home()));
    }

    #[test]
    fn rejects_the_parent_of_a_checkout_root() {
        let path = Path::new("/home/ana/Projects/Agentic/projects/p1/repos");
        assert!(!matches_root(ROOT, path, home()));
        assert!(!Settings::default().is_agent_checkout(path, home()));
    }

    #[test]
    fn rejects_a_different_prefix() {
        let elsewhere = Path::new("/home/ana/Projects/Other/projects/p1/repos/leteo");
        assert!(!matches_root(ROOT, elsewhere, home()));
        let other_home = Path::new("/home/bob/Projects/Agentic/projects/p1/repos/leteo");
        assert!(!matches_root(ROOT, other_home, home()));
        let climbs_out = Path::new("/home/ana/Projects/Agentic/projects/p1/repos/leteo/../..");
        assert!(!matches_root(ROOT, climbs_out, home()));
        assert!(!matches_root("", Path::new("/home/ana"), home()));
    }

    #[test]
    fn ignores_a_trailing_slash() {
        let path = Path::new("/home/ana/Projects/Agentic/projects/p1/repos/leteo/");
        assert!(matches_root(ROOT, path, home()));
        let slashed = "~/Projects/Agentic/projects/*/repos/*/";
        let bare = Path::new("/home/ana/Projects/Agentic/projects/p1/repos/leteo");
        assert!(matches_root(slashed, bare, home()));
    }

    #[test]
    fn expands_tilde_from_the_home_parameter() {
        let path = Path::new("/srv/users/ana/.cache/thing");
        assert!(matches_root("~/.cache", path, Path::new("/srv/users/ana")));
        assert!(!matches_root("~/.cache", path, home()));
        assert!(matches_root("/srv/users/ana/.cache", path, home()));
    }

    fn work() -> Vec<PathBuf> {
        vec![PathBuf::from("/home/u/work")]
    }

    #[test]
    fn is_protected_matches_by_component_not_string_prefix() {
        let list = work();
        assert!(is_protected(Path::new("/home/u/work/x"), &list));
        assert!(is_protected(Path::new("/home/u/work"), &list));
        assert!(!is_protected(Path::new("/home/u/workbench"), &list));
        assert!(!is_protected(Path::new("/home/u/workbench/x"), &list));
        assert!(!is_protected(Path::new("/home/u2"), &list));
        // A holder is protected: removing /home/u removes /home/u/work.
        assert!(is_protected(Path::new("/home/u"), &list));
        assert!(!is_protected(Path::new("/home/u/work"), &[]));
    }

    #[test]
    fn is_protected_agrees_with_protecting_entry() {
        let list = work();
        for (path, entries) in [
            ("/home/u/work", &list[..]),
            ("/home/u/work/x", &list[..]),
            ("/home/u", &list[..]),
            ("/home/u/workbench", &list[..]),
            ("/home/u/workbench/x", &list[..]),
            ("/home/u2", &list[..]),
            ("/home/u/work", &[][..]),
        ] {
            let path = Path::new(path);
            assert_eq!(
                is_protected(path, entries),
                protecting_entry(path, entries).is_some(),
                "{}",
                path.display()
            );
        }
    }

    #[test]
    fn protecting_entry_finds_equal_under_and_holding_paths() {
        let list = vec![PathBuf::from("/srv/data"), PathBuf::from("/home/u/work")];
        let entry = Some(&list[1]);
        assert_eq!(protecting_entry(Path::new("/home/u/work"), &list), entry);
        assert_eq!(
            protecting_entry(Path::new("/home/u/work/x/y"), &list),
            entry
        );
        assert_eq!(protecting_entry(Path::new("/home/u"), &list), entry);
        assert_eq!(
            protecting_entry(Path::new("/home/u/workbench"), &list),
            None
        );
        assert_eq!(protecting_entry(Path::new("/home/u/wor"), &list), None);
        assert_eq!(protecting_entry(Path::new("/home/v"), &list), None);
    }

    #[test]
    fn add_protected_path_normalises_slashes_and_dots() {
        let mut s = Settings::default();
        assert_eq!(
            s.add_protected_path("/home/u/work/"),
            Ok(PathBuf::from("/home/u/work"))
        );
        let mut s = Settings::default();
        assert_eq!(
            s.add_protected_path("  /home/u//work/./  "),
            Ok(PathBuf::from("/home/u/work"))
        );
        assert_eq!(s.protected_paths, work());
    }

    #[test]
    fn add_protected_path_rejects_bad_input() {
        use ProtectedPathError::*;
        let mut s = Settings::default();
        assert_eq!(s.add_protected_path(""), Err(Empty));
        assert_eq!(s.add_protected_path("  "), Err(Empty));
        assert_eq!(s.add_protected_path("work/x"), Err(Relative));
        assert_eq!(s.add_protected_path("~/work"), Err(Relative));
        assert_eq!(s.add_protected_path("./work"), Err(Relative));
        assert_eq!(s.add_protected_path("/home/u/../etc"), Err(ParentDir));
        assert!(s.protected_paths.is_empty());

        assert!(s.add_protected_path("/home/u/work").is_ok());
        assert_eq!(
            s.add_protected_path("/home/u/work/"),
            Err(Duplicate(PathBuf::from("/home/u/work")))
        );
        assert_eq!(s.protected_paths, work());
    }

    #[test]
    fn protected_path_errors_read_as_lowercase_copy() {
        use ProtectedPathError::*;
        let work = PathBuf::from("/home/u/work");
        assert_eq!(Empty.to_string(), "type a path");
        assert_eq!(Relative.to_string(), "type an absolute path");
        assert_eq!(ParentDir.to_string(), "a protected path cannot contain ..");
        assert_eq!(
            Duplicate(work.clone()).to_string(),
            "/home/u/work is already protected"
        );
        assert_eq!(
            NotListed(work).to_string(),
            "/home/u/work is not a protected path"
        );
    }

    #[test]
    fn remove_protected_path_normalises_and_reports_absent_entries() {
        let mut s = Settings {
            protected_paths: vec![PathBuf::from("/srv/data"), PathBuf::from("/home/u/work")],
            ..Settings::default()
        };
        assert_eq!(s.remove_protected_path("/home/u/work/"), Ok(()));
        assert_eq!(s.protected_paths, vec![PathBuf::from("/srv/data")]);
        assert_eq!(
            s.remove_protected_path("/home/u/work"),
            Err(ProtectedPathError::NotListed(PathBuf::from("/home/u/work")))
        );
        assert_eq!(s.remove_protected_path(" "), Err(ProtectedPathError::Empty));
        assert_eq!(s.protected_paths, vec![PathBuf::from("/srv/data")]);
    }

    fn stored(paths: &[&str]) -> Settings {
        Settings {
            protected_paths: paths.iter().map(PathBuf::from).collect(),
            ..Settings::default()
        }
    }

    #[test]
    fn checked_protected_paths_normalises_and_collapses_duplicates() {
        let checked = stored(&["/home/u/work/", "/srv/./data", "/home/u//work"])
            .checked_protected_paths()
            .unwrap();
        assert_eq!(
            checked.protected_paths,
            [PathBuf::from("/home/u/work"), PathBuf::from("/srv/data")]
        );
        assert_eq!(
            stored(&[]).checked_protected_paths(),
            Ok(Settings::default())
        );
    }

    #[test]
    fn checked_protected_paths_keeps_the_other_fields() {
        let s = Settings {
            stale_after_days: 3,
            ..stored(&["/srv/"])
        };
        let checked = s.checked_protected_paths().unwrap();
        assert_eq!(checked.stale_after_days, 3);
        assert_eq!(checked.protected_paths, [PathBuf::from("/srv")]);
    }

    #[test]
    fn checked_protected_paths_refuses_empty_relative_and_parent_dir_entries() {
        use ProtectedPathError::*;
        for (paths, want) in [
            (&["/srv", ""][..], StoredEmpty),
            (&["work"][..], StoredRelative(PathBuf::from("work"))),
            (&["./work"][..], StoredRelative(PathBuf::from("./work"))),
            (&["~/work"][..], StoredRelative(PathBuf::from("~/work"))),
            (&[" /work"][..], StoredRelative(PathBuf::from(" /work"))),
            (
                &["/srv", "/home/u/../u/work"][..],
                StoredParentDir(PathBuf::from("/home/u/../u/work")),
            ),
        ] {
            assert_eq!(stored(paths).checked_protected_paths(), Err(want));
        }
    }

    #[test]
    fn stored_entry_errors_name_the_entry() {
        use ProtectedPathError::*;
        assert_eq!(StoredEmpty.to_string(), "a protected path is empty");
        assert_eq!(
            StoredRelative(PathBuf::from("work")).to_string(),
            "protected path work is not absolute"
        );
        assert_eq!(
            StoredParentDir(PathBuf::from("/home/u/../u/work")).to_string(),
            "protected path /home/u/../u/work contains .."
        );
    }

    #[test]
    fn serde_round_trips_protected_paths() {
        let s = Settings {
            protected_paths: work(),
            ..Settings::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(
            json.ends_with(r#""protectedPaths":["/home/u/work"]}"#),
            "{json}"
        );
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn missing_fields_deserialise_to_their_defaults() {
        let old = format!(
            r#"{{"staleAfterDays":3,"agentCheckoutRoots":["{ROOT}"],"scanStaleAfterHours":24}}"#
        );
        let back: Settings = serde_json::from_str(&old).unwrap();
        assert_eq!(
            back,
            Settings {
                stale_after_days: 3,
                ..Settings::default()
            }
        );
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, Settings::default());
    }
}
