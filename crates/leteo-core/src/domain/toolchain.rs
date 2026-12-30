use super::Pin;

/// Which version manager installed a toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolchainManager {
    /// mise, under `~/.local/share/mise/installs`.
    Mise,
    /// asdf, under `~/.asdf/installs`.
    Asdf,
    /// nvm, under `~/.nvm/versions/node`.
    Nvm,
    /// pyenv, under `~/.pyenv/versions`.
    Pyenv,
    /// SDKMAN!, under `~/.sdkman/candidates`.
    Sdkman,
    /// rustup, under `~/.rustup/toolchains`.
    Rustup,
}

/// One installed toolchain version, and whether any project pins it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Toolchain {
    /// The manager that installed it.
    pub manager: ToolchainManager,
    /// Canonical tool name ([`canonical_tool`](super::canonical_tool)), e.g.
    /// "node", "python", "rust", "java".
    pub tool: String,
    /// The version directory's name, as on disk (e.g. "v20.11.0").
    pub version: String,
    /// The version directory's mtime, Unix seconds; `None` when not known.
    pub installed_at: Option<i64>,
    /// "No project pins this": set only by the post-walk pass; `false` when unknown.
    pub unpinned: bool,
}

/// Each manager's global default, as parsed pins. `None`: not read, so that
/// manager's Items are never flagged. `Some(vec![])`: read, and there is no default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolchainDefaults {
    /// mise's global `[tools]` table.
    pub mise: Option<Vec<Pin>>,
    /// asdf's `~/.tool-versions`.
    pub asdf: Option<Vec<Pin>>,
    /// nvm's `default` alias.
    pub nvm: Option<Vec<Pin>>,
    /// pyenv's `~/.pyenv/version`.
    pub pyenv: Option<Vec<Pin>>,
    /// SDKMAN!'s `current` links.
    pub sdkman: Option<Vec<Pin>>,
    /// rustup's `default_toolchain`.
    pub rustup: Option<Vec<Pin>>,
}

/// The flag's tooltip (DESIGN.md Package caches, D121/D123/D124).
pub const UNPINNED_TOOLTIP: &str = "No project on the scanned Volume pins this version, \
and it is not the global default. Pins in projects outside the scanned Volume, in \
directories the Scan could not read or was told to leave out, and inside toolchain install \
trees are not seen.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolchain_serialises_to_camel_case() {
        let toolchain = Toolchain {
            manager: ToolchainManager::Nvm,
            tool: "node".to_owned(),
            version: "v20.11.0".to_owned(),
            installed_at: Some(1_700_000_000),
            unpinned: true,
        };
        assert_eq!(
            serde_json::to_value(&toolchain).unwrap(),
            serde_json::json!({
                "manager": "nvm",
                "tool": "node",
                "version": "v20.11.0",
                "installedAt": 1_700_000_000,
                "unpinned": true,
            })
        );
    }

    #[test]
    fn manager_serialises_to_kebab_case() {
        for (manager, text) in [
            (ToolchainManager::Mise, r#""mise""#),
            (ToolchainManager::Asdf, r#""asdf""#),
            (ToolchainManager::Nvm, r#""nvm""#),
            (ToolchainManager::Pyenv, r#""pyenv""#),
            (ToolchainManager::Sdkman, r#""sdkman""#),
            (ToolchainManager::Rustup, r#""rustup""#),
        ] {
            assert_eq!(serde_json::to_string(&manager).unwrap(), text);
        }
    }

    #[test]
    fn defaults_are_unread_for_every_manager() {
        let defaults = ToolchainDefaults::default();
        assert!(defaults.mise.is_none());
        assert!(defaults.asdf.is_none());
        assert!(defaults.nvm.is_none());
        assert!(defaults.pyenv.is_none());
        assert!(defaults.sdkman.is_none());
        assert!(defaults.rustup.is_none());
    }

    #[test]
    fn unpinned_tooltip_says_pins_outside_the_volume_are_not_seen() {
        assert!(UNPINNED_TOOLTIP.contains("outside the scanned Volume"));
    }
}
