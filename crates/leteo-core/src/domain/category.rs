/// The rail screen an Item is listed under.
///
/// A Category is deliberately coarse: it picks the screen, nothing more. The
/// finer kind of an Item (Cargo `target/`, pacman cache, …) is the detector's
/// `label`, so no parallel enum of kinds is to be added next to this one.
///
/// Rule of thumb: per-project directories (`target/`, `node_modules`,
/// virtualenvs, `build/`) go to [`Category::BuildArtifacts`]; user-global tool
/// caches and toolchains go to [`Category::PackageCaches`].
///
/// The serde names equal the rail's `NavId` values in `src/nav.ts`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    /// Per-project build output and dependency directories.
    BuildArtifacts,
    /// User-global tool caches, toolchains and system package caches.
    PackageCaches,
    /// Container images, layers and volumes.
    Containers,
    /// Filesystem snapshots.
    Snapshots,
    /// Large files and games: space that is the user's call.
    #[serde(rename = "large-files")]
    LargeFilesGames,
    /// System-wide application data, logs and dumps.
    SystemApps,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialises_each_category_to_its_rail_id() {
        let cases = [
            (Category::BuildArtifacts, "build-artifacts"),
            (Category::PackageCaches, "package-caches"),
            (Category::Containers, "containers"),
            (Category::Snapshots, "snapshots"),
            (Category::LargeFilesGames, "large-files"),
            (Category::SystemApps, "system-apps"),
        ];
        for (category, id) in cases {
            let json = serde_json::to_string(&category).unwrap();
            assert_eq!(json, format!("\"{id}\""));
            let back: Category = serde_json::from_str(&json).unwrap();
            assert_eq!(back, category);
        }
    }

    // The order feeds Step order and the Plan fingerprint: changing it
    // reorders every Plan and changes every fingerprint.
    #[test]
    fn category_order_follows_the_rail() {
        let rail = [
            Category::BuildArtifacts,
            Category::PackageCaches,
            Category::Containers,
            Category::Snapshots,
            Category::LargeFilesGames,
            Category::SystemApps,
        ];
        let mut sorted = rail;
        sorted.sort();
        assert_eq!(sorted, rail);
        assert!(rail.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
