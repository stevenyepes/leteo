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
    /// Paths the Scan never enters, so nothing at or below them is an Item.
    /// Absolute and normalised; see [`Settings::add_excluded_path`] and, for
    /// a file edited by hand, [`Settings::checked_excluded_paths`].
    pub excluded_paths: Vec<PathBuf>,
    /// UUIDs of Volumes hidden from the Volume picker and never scanned.
    pub ignored_volumes: Vec<String>,
    /// Ids of detectors that claim nothing. Disabled ids are stored, so a
    /// detector added later starts enabled.
    pub disabled_detectors: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            stale_after_days: 14,
            agent_checkout_roots: vec!["~/Projects/Agentic/projects/*/repos/*".to_string()],
            scan_stale_after_hours: 24,
            protected_paths: Vec::new(),
            excluded_paths: Vec::new(),
            ignored_volumes: Vec::new(),
            disabled_detectors: Vec::new(),
        }
    }
}

impl Settings {
    /// [`scan_stale_after_hours`](Settings::scan_stale_after_hours) in seconds.
    pub fn scan_stale_after_secs(&self) -> u64 {
        u64::from(self.scan_stale_after_hours) * 3600
    }

    /// Whether `path` is, or lies below, any of the
    /// [`agent_checkout_roots`](Settings::agent_checkout_roots). A stored
    /// root that normalises to `/` or `~` is skipped, so a file edited by
    /// hand cannot mark the whole Volume or all of home as agent checkouts.
    pub fn is_agent_checkout(&self, path: &Path, home: &Path) -> bool {
        self.agent_checkout_roots
            .iter()
            .filter(|root| !normalise(root).is_some_and(|entry| is_whole_tree(&entry)))
            .any(|root| matches_root(root, path, home))
    }

    /// Validates and normalises `raw`, then appends it to
    /// [`protected_paths`](Settings::protected_paths). Returns the stored entry.
    ///
    /// Surrounding whitespace, a trailing `/`, repeated `/` and `.` components
    /// are dropped. The entry must be absolute (`~` is not expanded), must not
    /// contain `..` and must not already be listed. The check is lexical only.
    pub fn add_protected_path(&mut self, raw: &str) -> Result<PathBuf, ProtectedPathError> {
        let entry = normalise(raw).ok_or(ProtectedPathError::Empty)?;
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
        let entry = normalise(raw).ok_or(ProtectedPathError::Empty)?;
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

    /// Validates and normalises `raw`, then appends it to
    /// [`excluded_paths`](Settings::excluded_paths). Returns the stored entry.
    ///
    /// Normalised as in [`add_protected_path`](Settings::add_protected_path).
    /// The entry must be absolute (`~` is not expanded), must not contain `..`,
    /// must not be `/` itself and must not already be listed. It need not
    /// exist. The check is lexical only.
    pub fn add_excluded_path(&mut self, raw: &str) -> Result<PathBuf, ExcludedPathError> {
        let entry = normalise(raw).ok_or(ExcludedPathError::Empty)?;
        if entry.components().next() != Some(Component::RootDir) {
            return Err(ExcludedPathError::Relative);
        }
        if entry.components().any(|c| c == Component::ParentDir) {
            return Err(ExcludedPathError::ParentDir);
        }
        if entry.parent().is_none() {
            return Err(ExcludedPathError::Root);
        }
        if self.excluded_paths.contains(&entry) {
            return Err(ExcludedPathError::Duplicate(entry));
        }
        self.excluded_paths.push(entry.clone());
        Ok(entry)
    }

    /// Removes the entry of [`excluded_paths`](Settings::excluded_paths)
    /// equal to `raw`, after the same normalisation as
    /// [`add_excluded_path`](Settings::add_excluded_path).
    pub fn remove_excluded_path(&mut self, raw: &str) -> Result<(), ExcludedPathError> {
        let entry = normalise(raw).ok_or(ExcludedPathError::Empty)?;
        let before = self.excluded_paths.len();
        self.excluded_paths.retain(|p| *p != entry);
        if self.excluded_paths.len() == before {
            return Err(ExcludedPathError::NotListed(entry));
        }
        Ok(())
    }

    /// Checks [`excluded_paths`](Settings::excluded_paths) as read from a
    /// file the user may have edited by hand, and returns the settings with
    /// every entry normalised, as
    /// [`checked_protected_paths`](Settings::checked_protected_paths) does.
    ///
    /// # Errors
    ///
    /// The first entry that is empty, not absolute, contains `..` or is `/`
    /// itself, as [`ExcludedPathError::StoredEmpty`],
    /// [`StoredRelative`](ExcludedPathError::StoredRelative),
    /// [`StoredParentDir`](ExcludedPathError::StoredParentDir) or
    /// [`StoredRoot`](ExcludedPathError::StoredRoot).
    pub fn checked_excluded_paths(mut self) -> Result<Self, ExcludedPathError> {
        let mut checked: Vec<PathBuf> = Vec::with_capacity(self.excluded_paths.len());
        for stored in &self.excluded_paths {
            let entry: PathBuf = stored.components().collect();
            if entry.as_os_str().is_empty() {
                return Err(ExcludedPathError::StoredEmpty);
            }
            if entry.components().next() != Some(Component::RootDir) {
                return Err(ExcludedPathError::StoredRelative(stored.clone()));
            }
            if entry.components().any(|c| c == Component::ParentDir) {
                return Err(ExcludedPathError::StoredParentDir(stored.clone()));
            }
            if entry.parent().is_none() {
                return Err(ExcludedPathError::StoredRoot(stored.clone()));
            }
            if !checked.contains(&entry) {
                checked.push(entry);
            }
        }
        self.excluded_paths = checked;
        Ok(self)
    }

    /// Validates and normalises `raw`, then appends it to
    /// [`agent_checkout_roots`](Settings::agent_checkout_roots). Returns the
    /// stored entry.
    ///
    /// Normalised as in [`add_protected_path`](Settings::add_protected_path),
    /// so `~/work/` is stored as `~/work`. The entry must start with `/` or
    /// `~/`, must name a folder below `/` or `~` rather than either itself,
    /// must not contain `..`, may use `*` only as a whole component (see
    /// [`matches_root`]) and must not already be listed. Stored entries are
    /// not checked at load, so a file edited by hand keeps loading.
    pub fn add_agent_checkout_root(&mut self, raw: &str) -> Result<String, AgentRootError> {
        let trimmed = raw.trim();
        let entry = normalise(trimmed).ok_or(AgentRootError::Empty)?;
        if !(trimmed.starts_with('/') || trimmed.starts_with("~/")) {
            return Err(AgentRootError::Unrooted);
        }
        if is_whole_tree(&entry) {
            return Err(AgentRootError::WholeTree);
        }
        if entry.components().any(|c| c == Component::ParentDir) {
            return Err(AgentRootError::ParentDir);
        }
        if entry.components().any(|c| match c {
            Component::Normal(name) => name != "*" && name.to_string_lossy().contains('*'),
            _ => false,
        }) {
            return Err(AgentRootError::PartialWildcard);
        }
        let entry = entry.to_string_lossy().into_owned();
        if self
            .agent_checkout_roots
            .iter()
            .any(|root| same_root(root, &entry))
        {
            return Err(AgentRootError::Duplicate(entry));
        }
        self.agent_checkout_roots.push(entry.clone());
        Ok(entry)
    }

    /// Removes every entry of
    /// [`agent_checkout_roots`](Settings::agent_checkout_roots) equal to `raw`
    /// once both are normalised as in
    /// [`add_agent_checkout_root`](Settings::add_agent_checkout_root). The
    /// default root may be removed, and the list may become empty.
    pub fn remove_agent_checkout_root(&mut self, raw: &str) -> Result<(), AgentRootError> {
        let entry = normalise(raw).ok_or(AgentRootError::Empty)?;
        let entry = entry.to_string_lossy().into_owned();
        let before = self.agent_checkout_roots.len();
        self.agent_checkout_roots
            .retain(|root| !same_root(root, &entry));
        if self.agent_checkout_roots.len() == before {
            return Err(AgentRootError::NotListed(entry));
        }
        Ok(())
    }

    /// Adds `uuid`, trimmed, to [`ignored_volumes`](Settings::ignored_volumes)
    /// when `ignored`, or removes it otherwise. Idempotent. The Volume need
    /// not be mounted, so one that is gone can still be un-ignored.
    pub fn set_volume_ignored(&mut self, uuid: &str, ignored: bool) -> Result<(), VolumeIdError> {
        let uuid = uuid.trim();
        if uuid.is_empty() {
            return Err(VolumeIdError::Empty);
        }
        set_member(&mut self.ignored_volumes, uuid, ignored);
        Ok(())
    }

    /// Enables or disables the detector `id`, one of `known`, by removing it
    /// from or adding it to [`disabled_detectors`](Settings::disabled_detectors).
    /// Idempotent. The caller passes the valid ids, so core stays unaware of
    /// the registry.
    pub fn set_detector_enabled(
        &mut self,
        id: &str,
        enabled: bool,
        known: &[&str],
    ) -> Result<(), DetectorIdError> {
        if !known.contains(&id) {
            return Err(DetectorIdError::Unknown(id.to_string()));
        }
        set_member(&mut self.disabled_detectors, id, !enabled);
        Ok(())
    }

    /// Whether the detector `id` is enabled, that is, not listed in
    /// [`disabled_detectors`](Settings::disabled_detectors).
    pub fn detector_enabled(&self, id: &str) -> bool {
        !self.disabled_detectors.iter().any(|d| d == id)
    }

    /// Sets [`stale_after_days`](Settings::stale_after_days), refusing values
    /// outside 1 to 3650. A stored out-of-range value is not checked at load.
    pub fn set_stale_after_days(&mut self, days: u32) -> Result<(), ThresholdError> {
        if !(1..=3650).contains(&days) {
            return Err(ThresholdError::StaleAfterDays);
        }
        self.stale_after_days = days;
        Ok(())
    }

    /// Sets [`scan_stale_after_hours`](Settings::scan_stale_after_hours),
    /// refusing values outside 1 to 8760. A stored out-of-range value is not
    /// checked at load.
    pub fn set_scan_stale_after_hours(&mut self, hours: u32) -> Result<(), ThresholdError> {
        if !(1..=8760).contains(&hours) {
            return Err(ThresholdError::ScanStaleAfterHours);
        }
        self.scan_stale_after_hours = hours;
        Ok(())
    }
}

/// Whether the stored agent checkout root `stored`, which may have been
/// edited by hand, normalises to `entry`.
fn same_root(stored: &str, entry: &str) -> bool {
    normalise(stored).is_some_and(|root| root == Path::new(entry))
}

/// Whether the normalised agent checkout root `entry` is `/` or `~` itself,
/// which would match the whole Volume or all of home.
fn is_whole_tree(entry: &Path) -> bool {
    entry == Path::new("/") || entry == Path::new("~")
}

/// Adds `value` to `list` when `present` and it is missing, or removes it
/// when not `present`.
fn set_member(list: &mut Vec<String>, value: &str, present: bool) {
    if !present {
        list.retain(|v| v != value);
    } else if !list.iter().any(|v| v == value) {
        list.push(value.to_string());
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

/// Why an excluded entry was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExcludedPathError {
    /// Nothing but whitespace was given.
    Empty,
    /// The path does not start at `/`.
    Relative,
    /// The path contains a `..` component.
    ParentDir,
    /// The path is `/`, which would exclude the whole Volume.
    Root,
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
    /// A stored entry, as written, normalises to `/`, which would exclude the
    /// whole Volume.
    StoredRoot(PathBuf),
}

impl fmt::Display for ExcludedPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("type a path"),
            Self::Relative => f.write_str("type an absolute path"),
            Self::ParentDir => f.write_str("an excluded path cannot contain .."),
            Self::Root => f.write_str("excluding / would skip the whole Volume"),
            Self::Duplicate(path) => write!(f, "{} is already excluded", path.display()),
            Self::NotListed(path) => write!(f, "{} is not an excluded path", path.display()),
            Self::StoredEmpty => f.write_str("an excluded path is empty"),
            Self::StoredRelative(path) => {
                write!(f, "excluded path {} is not absolute", path.display())
            }
            Self::StoredParentDir(path) => {
                write!(f, "excluded path {} contains ..", path.display())
            }
            Self::StoredRoot(path) => {
                write!(
                    f,
                    "excluded path {} would skip the whole Volume",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for ExcludedPathError {}

/// Why an agent checkout root was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentRootError {
    /// Nothing but whitespace was given.
    Empty,
    /// The root starts with neither `/` nor `~/`.
    Unrooted,
    /// The root normalises to `/` or `~`, which would mark the whole Volume
    /// or all of home as agent checkouts.
    WholeTree,
    /// The root contains a `..` component.
    ParentDir,
    /// A component holds `*` alongside other characters, as in `foo*` or `**`.
    PartialWildcard,
    /// The normalised root is already listed.
    Duplicate(String),
    /// The normalised root is not listed, so there is nothing to remove.
    NotListed(String),
}

impl fmt::Display for AgentRootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("type a path"),
            Self::Unrooted => f.write_str("type a path starting with / or ~/"),
            Self::WholeTree => f.write_str("a checkout root must name a folder below / or ~"),
            Self::ParentDir => f.write_str("an agent checkout root cannot contain .."),
            Self::PartialWildcard => f.write_str("* must be a whole path component"),
            Self::Duplicate(root) => write!(f, "{root} is already listed"),
            Self::NotListed(root) => write!(f, "{root} is not listed"),
        }
    }
}

impl std::error::Error for AgentRootError {}

/// Why a Volume id was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VolumeIdError {
    /// Nothing but whitespace was given.
    Empty,
}

impl fmt::Display for VolumeIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("a Volume needs a UUID"),
        }
    }
}

impl std::error::Error for VolumeIdError {}

/// Why a detector id was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetectorIdError {
    /// The id is not one of the known detectors.
    Unknown(String),
}

impl fmt::Display for DetectorIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(id) => write!(f, "{id} is not a detector"),
        }
    }
}

impl std::error::Error for DetectorIdError {}

/// Why a threshold was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThresholdError {
    /// [`Settings::stale_after_days`] outside 1 to 3650.
    StaleAfterDays,
    /// [`Settings::scan_stale_after_hours`] outside 1 to 8760.
    ScanStaleAfterHours,
}

impl fmt::Display for ThresholdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StaleAfterDays => f.write_str("type a number of days from 1 to 3650"),
            Self::ScanStaleAfterHours => f.write_str("type a number of hours from 1 to 8760"),
        }
    }
}

impl std::error::Error for ThresholdError {}

/// Trims `raw` and rebuilds it from its components, which drops a trailing
/// `/`, repeated `/` and `.` components. `None` when only whitespace is left.
fn normalise(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(Path::new(trimmed).components().collect())
}

/// Whether `path` equals, or lies below, an entry of `list`.
///
/// Unlike [`is_protected`], a path that merely holds an entry is not
/// excluded: excluding `/home/u/work` must not hide `/home/u`. The comparison
/// is component by component, so `/home/u/workbench` is not under
/// `/home/u/work`. No filesystem access.
pub fn is_excluded(path: &Path, list: &[PathBuf]) -> bool {
    list.iter().any(|entry| path.starts_with(entry))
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
        assert!(s.excluded_paths.is_empty());
        assert!(s.ignored_volumes.is_empty());
        assert!(s.disabled_detectors.is_empty());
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
                r#"{{"staleAfterDays":14,"agentCheckoutRoots":["{ROOT}"],"scanStaleAfterHours":24,"protectedPaths":[],"excludedPaths":[],"ignoredVolumes":[],"disabledDetectors":[]}}"#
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
            json.contains(r#""protectedPaths":["/home/u/work"],"#),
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

    #[test]
    fn a_pre_m5_file_loads_with_the_new_lists_empty() {
        let old = format!(
            r#"{{"staleAfterDays":3,"agentCheckoutRoots":["{ROOT}"],"scanStaleAfterHours":24,"protectedPaths":["/home/u/work"]}}"#
        );
        let back: Settings = serde_json::from_str(&old).unwrap();
        assert_eq!(back.protected_paths, work());
        assert!(back.excluded_paths.is_empty());
        assert!(back.ignored_volumes.is_empty());
        assert!(back.disabled_detectors.is_empty());
    }

    #[test]
    fn serde_round_trips_the_new_lists() {
        let s = Settings {
            excluded_paths: work(),
            ignored_volumes: vec!["1234-ABCD".to_string()],
            disabled_detectors: vec!["docker".to_string()],
            ..Settings::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(
            json.ends_with(
                r#""excludedPaths":["/home/u/work"],"ignoredVolumes":["1234-ABCD"],"disabledDetectors":["docker"]}"#
            ),
            "{json}"
        );
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn is_excluded_is_equal_or_under_by_component() {
        let list = work();
        assert!(is_excluded(Path::new("/home/u/work/x"), &list));
        assert!(is_excluded(Path::new("/home/u/work"), &list));
        assert!(!is_excluded(Path::new("/home/u/workbench"), &list));
        assert!(!is_excluded(Path::new("/home/u/workbench/x"), &list));
        // A holder is not excluded, unlike a holder of a protected path.
        assert!(!is_excluded(Path::new("/home/u"), &list));
        assert!(!is_excluded(Path::new("/home/u/work"), &[]));
    }

    #[test]
    fn add_excluded_path_normalises_and_accepts_a_path_that_does_not_exist() {
        let mut s = Settings::default();
        assert_eq!(
            s.add_excluded_path("  /home/u//work/./  "),
            Ok(PathBuf::from("/home/u/work"))
        );
        let missing = "/nonexistent/leteo/excluded/path";
        assert_eq!(s.add_excluded_path(missing), Ok(PathBuf::from(missing)));
        assert_eq!(
            s.excluded_paths,
            [PathBuf::from("/home/u/work"), PathBuf::from(missing)]
        );
        assert!(s.protected_paths.is_empty());
    }

    #[test]
    fn add_excluded_path_rejects_bad_input_with_its_copy() {
        use ExcludedPathError::*;
        let mut s = Settings::default();
        for (raw, want, copy) in [
            ("", Empty, "type a path"),
            ("  ", Empty, "type a path"),
            ("work/x", Relative, "type an absolute path"),
            ("~/work", Relative, "type an absolute path"),
            ("./work", Relative, "type an absolute path"),
            (
                "/home/u/../etc",
                ParentDir,
                "an excluded path cannot contain ..",
            ),
            ("/", Root, "excluding / would skip the whole Volume"),
            ("//./", Root, "excluding / would skip the whole Volume"),
        ] {
            let got = s.add_excluded_path(raw);
            assert_eq!(got, Err(want), "{raw:?}");
            assert_eq!(got.unwrap_err().to_string(), copy, "{raw:?}");
        }
        assert!(s.excluded_paths.is_empty());

        assert!(s.add_excluded_path("/home/u/work").is_ok());
        let dup = s.add_excluded_path("/home/u/work/");
        assert_eq!(dup, Err(Duplicate(PathBuf::from("/home/u/work"))));
        assert_eq!(
            dup.unwrap_err().to_string(),
            "/home/u/work is already excluded"
        );
        assert_eq!(s.excluded_paths, work());
    }

    #[test]
    fn remove_excluded_path_normalises_and_reports_absent_entries() {
        let mut s = Settings {
            excluded_paths: vec![PathBuf::from("/srv/data"), PathBuf::from("/home/u/work")],
            ..Settings::default()
        };
        assert_eq!(s.remove_excluded_path("/home/u/work/"), Ok(()));
        assert_eq!(s.excluded_paths, vec![PathBuf::from("/srv/data")]);
        let absent = s.remove_excluded_path("/home/u/work");
        assert_eq!(
            absent,
            Err(ExcludedPathError::NotListed(PathBuf::from("/home/u/work")))
        );
        assert_eq!(
            absent.unwrap_err().to_string(),
            "/home/u/work is not an excluded path"
        );
        assert_eq!(s.remove_excluded_path(" "), Err(ExcludedPathError::Empty));
        assert_eq!(s.excluded_paths, vec![PathBuf::from("/srv/data")]);
    }

    fn stored_excluded(paths: &[&str]) -> Settings {
        Settings {
            excluded_paths: paths.iter().map(PathBuf::from).collect(),
            ..Settings::default()
        }
    }

    #[test]
    fn checked_excluded_paths_normalises_and_collapses_duplicates() {
        let s = Settings {
            stale_after_days: 3,
            ..stored_excluded(&["/home/u/work/", "/srv/./data", "/home/u//work"])
        };
        let checked = s.checked_excluded_paths().unwrap();
        assert_eq!(
            checked.excluded_paths,
            [PathBuf::from("/home/u/work"), PathBuf::from("/srv/data")]
        );
        assert_eq!(checked.stale_after_days, 3);
        assert_eq!(
            stored_excluded(&[]).checked_excluded_paths(),
            Ok(Settings::default())
        );
    }

    #[test]
    fn checked_excluded_paths_refuses_empty_relative_parent_dir_and_root_entries() {
        use ExcludedPathError::*;
        for (paths, want, copy) in [
            (&["/srv", ""][..], StoredEmpty, "an excluded path is empty"),
            (
                &["work"][..],
                StoredRelative(PathBuf::from("work")),
                "excluded path work is not absolute",
            ),
            (
                &["~/work"][..],
                StoredRelative(PathBuf::from("~/work")),
                "excluded path ~/work is not absolute",
            ),
            (
                &["/srv", "/home/u/../u/work"][..],
                StoredParentDir(PathBuf::from("/home/u/../u/work")),
                "excluded path /home/u/../u/work contains ..",
            ),
            (
                &["/srv", "/"][..],
                StoredRoot(PathBuf::from("/")),
                "excluded path / would skip the whole Volume",
            ),
            (
                &["//"][..],
                StoredRoot(PathBuf::from("//")),
                "excluded path // would skip the whole Volume",
            ),
            (
                &["/."][..],
                StoredRoot(PathBuf::from("/.")),
                "excluded path /. would skip the whole Volume",
            ),
        ] {
            let got = stored_excluded(paths).checked_excluded_paths();
            assert_eq!(got, Err(want));
            assert_eq!(got.unwrap_err().to_string(), copy);
        }
    }

    #[test]
    fn add_agent_checkout_root_accepts_rooted_entries() {
        let mut s = Settings {
            agent_checkout_roots: Vec::new(),
            ..Settings::default()
        };
        for (raw, stored) in [
            (ROOT, ROOT),
            ("  /srv/agents//*/./repos/*/  ", "/srv/agents/*/repos/*"),
            ("~/work/", "~/work"),
            ("/srv/worktrees", "/srv/worktrees"),
        ] {
            assert_eq!(
                s.add_agent_checkout_root(raw),
                Ok(stored.to_string()),
                "{raw:?}"
            );
        }
        assert_eq!(
            s.agent_checkout_roots,
            [ROOT, "/srv/agents/*/repos/*", "~/work", "/srv/worktrees"]
        );
    }

    #[test]
    fn add_agent_checkout_root_refuses_slash_and_tilde_roots() {
        let mut s = Settings::default();
        for raw in ["/", "//", "/.", " / ", "~/", "~//", "~/."] {
            let got = s.add_agent_checkout_root(raw);
            assert_eq!(got, Err(AgentRootError::WholeTree), "{raw:?}");
            assert_eq!(
                got.unwrap_err().to_string(),
                "a checkout root must name a folder below / or ~",
                "{raw:?}"
            );
        }
        assert_eq!(s.agent_checkout_roots, [ROOT]);
    }

    #[test]
    fn a_stored_slash_or_tilde_root_marks_nothing_as_an_agent_checkout() {
        let path = Path::new("/home/ana/.vscode/extensions/x/node_modules");
        for stored in ["/", "~", "~/", "//", "~/."] {
            let s = Settings {
                agent_checkout_roots: vec![stored.to_string()],
                ..Settings::default()
            };
            assert!(!s.is_agent_checkout(path, home()), "{stored:?}");
            assert!(!s.is_agent_checkout(home(), home()), "{stored:?}");
        }
        let s = Settings {
            agent_checkout_roots: vec!["~".to_string(), ROOT.to_string()],
            ..Settings::default()
        };
        let checkout = Path::new("/home/ana/Projects/Agentic/projects/p1/repos/leteo");
        assert!(s.is_agent_checkout(checkout, home()));
        assert!(!s.is_agent_checkout(path, home()));
    }

    #[test]
    fn add_agent_checkout_root_rejects_bad_input_with_its_copy() {
        use AgentRootError::*;
        let mut s = Settings::default();
        for (raw, want, copy) in [
            ("", Empty, "type a path"),
            ("  ", Empty, "type a path"),
            ("work/*", Unrooted, "type a path starting with / or ~/"),
            ("./work", Unrooted, "type a path starting with / or ~/"),
            ("~", Unrooted, "type a path starting with / or ~/"),
            ("~ana/work", Unrooted, "type a path starting with / or ~/"),
            ("*/repos", Unrooted, "type a path starting with / or ~/"),
            (
                "~/work/../etc",
                ParentDir,
                "an agent checkout root cannot contain ..",
            ),
            (
                "~/foo*",
                PartialWildcard,
                "* must be a whole path component",
            ),
            (
                "/srv/**",
                PartialWildcard,
                "* must be a whole path component",
            ),
            (
                "/srv/*x/repos",
                PartialWildcard,
                "* must be a whole path component",
            ),
        ] {
            let got = s.add_agent_checkout_root(raw);
            assert_eq!(got, Err(want), "{raw:?}");
            assert_eq!(got.unwrap_err().to_string(), copy, "{raw:?}");
        }
        assert_eq!(s.agent_checkout_roots, [ROOT]);

        let dup = s.add_agent_checkout_root("~/Projects/Agentic/projects/*/repos/*/");
        assert_eq!(dup, Err(Duplicate(ROOT.to_string())));
        assert_eq!(
            dup.unwrap_err().to_string(),
            format!("{ROOT} is already listed")
        );
        assert_eq!(s.agent_checkout_roots, [ROOT]);
    }

    #[test]
    fn remove_agent_checkout_root_removes_the_default_and_may_empty_the_list() {
        let mut s = Settings::default();
        assert!(s.add_agent_checkout_root("/srv/agents/*").is_ok());
        assert_eq!(s.remove_agent_checkout_root(&format!(" {ROOT}/ ")), Ok(()));
        assert_eq!(s.agent_checkout_roots, ["/srv/agents/*"]);
        assert_eq!(s.remove_agent_checkout_root("/srv/agents/*"), Ok(()));
        assert!(s.agent_checkout_roots.is_empty());

        let absent = s.remove_agent_checkout_root(ROOT);
        assert_eq!(absent, Err(AgentRootError::NotListed(ROOT.to_string())));
        assert_eq!(
            absent.unwrap_err().to_string(),
            format!("{ROOT} is not listed")
        );
        assert_eq!(
            s.remove_agent_checkout_root(" "),
            Err(AgentRootError::Empty)
        );
    }

    #[test]
    fn remove_agent_checkout_root_matches_a_hand_edited_entry() {
        let mut s = Settings {
            agent_checkout_roots: vec!["/srv//agents/*/".to_string(), "foo*".to_string()],
            ..Settings::default()
        };
        assert_eq!(s.remove_agent_checkout_root("/srv/agents/*"), Ok(()));
        assert_eq!(s.remove_agent_checkout_root("foo*"), Ok(()));
        assert!(s.agent_checkout_roots.is_empty());
    }

    #[test]
    fn stored_agent_checkout_roots_are_not_checked_at_load() {
        let json = r#"{"agentCheckoutRoots":["relative/foo*","~/a/../b","~","/"]}"#;
        let back: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(
            back.agent_checkout_roots,
            ["relative/foo*", "~/a/../b", "~", "/"]
        );
    }

    #[test]
    fn set_volume_ignored_is_an_idempotent_set() {
        let mut s = Settings::default();
        assert_eq!(s.set_volume_ignored(" 1234-ABCD ", true), Ok(()));
        assert_eq!(s.set_volume_ignored("1234-ABCD", true), Ok(()));
        assert_eq!(s.set_volume_ignored("unmounted-uuid", true), Ok(()));
        assert_eq!(s.ignored_volumes, ["1234-ABCD", "unmounted-uuid"]);
        assert_eq!(s.set_volume_ignored("1234-ABCD", false), Ok(()));
        assert_eq!(s.set_volume_ignored("1234-ABCD", false), Ok(()));
        assert_eq!(s.ignored_volumes, ["unmounted-uuid"]);
    }

    #[test]
    fn set_volume_ignored_refuses_an_empty_id() {
        let mut s = Settings::default();
        for raw in ["", "   "] {
            let got = s.set_volume_ignored(raw, true);
            assert_eq!(got, Err(VolumeIdError::Empty));
            assert_eq!(got.unwrap_err().to_string(), "a Volume needs a UUID");
            assert_eq!(s.set_volume_ignored(raw, false), Err(VolumeIdError::Empty));
        }
        assert!(s.ignored_volumes.is_empty());
    }

    const DETECTORS: &[&str] = &["docker", "trash", "cache-remainder"];

    #[test]
    fn set_detector_enabled_is_an_idempotent_set_of_disabled_ids() {
        let mut s = Settings::default();
        assert!(s.detector_enabled("docker"));
        assert_eq!(s.set_detector_enabled("docker", false, DETECTORS), Ok(()));
        assert_eq!(s.set_detector_enabled("docker", false, DETECTORS), Ok(()));
        assert_eq!(s.disabled_detectors, ["docker"]);
        assert!(!s.detector_enabled("docker"));
        assert!(s.detector_enabled("trash"));

        assert_eq!(s.set_detector_enabled("docker", true, DETECTORS), Ok(()));
        assert_eq!(s.set_detector_enabled("docker", true, DETECTORS), Ok(()));
        assert!(s.disabled_detectors.is_empty());
        assert!(s.detector_enabled("docker"));
    }

    #[test]
    fn set_detector_enabled_refuses_an_unknown_id() {
        let mut s = Settings::default();
        for enabled in [true, false] {
            let got = s.set_detector_enabled("npm-typo", enabled, DETECTORS);
            assert_eq!(got, Err(DetectorIdError::Unknown("npm-typo".to_string())));
            assert_eq!(got.unwrap_err().to_string(), "npm-typo is not a detector");
        }
        assert!(s.disabled_detectors.is_empty());
    }

    #[test]
    fn detector_enabled_ignores_an_unknown_stored_id() {
        let s = Settings {
            disabled_detectors: vec!["gone".to_string()],
            ..Settings::default()
        };
        assert!(!s.detector_enabled("gone"));
        assert!(s.detector_enabled("docker"));
    }

    #[test]
    fn set_stale_after_days_accepts_1_to_3650() {
        let mut s = Settings::default();
        for days in [0, 3651, u32::MAX] {
            let got = s.set_stale_after_days(days);
            assert_eq!(got, Err(ThresholdError::StaleAfterDays), "{days}");
            assert_eq!(
                got.unwrap_err().to_string(),
                "type a number of days from 1 to 3650"
            );
        }
        assert_eq!(s.stale_after_days, 14);
        for days in [1, 3650, 1] {
            assert_eq!(s.set_stale_after_days(days), Ok(()));
            assert_eq!(s.stale_after_days, days);
        }
    }

    #[test]
    fn set_scan_stale_after_hours_accepts_1_to_8760() {
        let mut s = Settings::default();
        for hours in [0, 8761, u32::MAX] {
            let got = s.set_scan_stale_after_hours(hours);
            assert_eq!(got, Err(ThresholdError::ScanStaleAfterHours), "{hours}");
            assert_eq!(
                got.unwrap_err().to_string(),
                "type a number of hours from 1 to 8760"
            );
        }
        assert_eq!(s.scan_stale_after_hours, 24);
        for hours in [1, 8760, 8760] {
            assert_eq!(s.set_scan_stale_after_hours(hours), Ok(()));
            assert_eq!(s.scan_stale_after_hours, hours);
        }
    }

    #[test]
    fn stored_out_of_range_thresholds_still_load() {
        let json = r#"{"staleAfterDays":0,"scanStaleAfterHours":9000}"#;
        let back: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(back.stale_after_days, 0);
        assert_eq!(back.scan_stale_after_hours, 9000);
    }
}
