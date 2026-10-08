use std::path::{Component, Path};

/// User preferences that shape what is pre-selected and what is protected.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Days without use after which a regenerable Item counts as stale.
    pub stale_after_days: u32,
    /// Patterns for directories holding agent checkouts, matched by [`matches_root`].
    pub agent_checkout_roots: Vec<String>,
    /// Hours after which a cached Scan is shown as stale. Unrelated to
    /// [`stale_after_days`](Settings::stale_after_days), which governs Items.
    pub scan_stale_after_hours: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            stale_after_days: 14,
            agent_checkout_roots: vec!["~/Projects/Agentic/projects/*/repos/*".to_string()],
            scan_stale_after_hours: 24,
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
                r#"{{"staleAfterDays":14,"agentCheckoutRoots":["{ROOT}"],"scanStaleAfterHours":24}}"#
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
}
