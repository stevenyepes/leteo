use std::fmt;

/// The smallest journal size [`PrivilegedOp::JournalVacuum`] may shrink to: 16 MiB.
pub const MIN_JOURNAL_SIZE_BYTES: u64 = 16 * 1024 * 1024;

/// One privileged action, from a closed set.
///
/// Every op runs as root, through polkit. An action op is a Gate: it runs only
/// after the user approves the exact argv that [`PrivilegedOp::commands`]
/// renders. A query op ([`PrivilegedOp::is_query`]) only reads, and renders no
/// argv. The `leteo-helper` deserialises this type, so its JSON shape
/// (`tag = "op"`, kebab-case op names, camelCase fields) is a contract.
///
/// No op carries a path. Where a path is needed it is fixed inside
/// [`PrivilegedOp::commands`], or discovered by the helper as root for a query
/// op, so the caller cannot point root at another one.
///
/// Deserialising validates: it rejects an unknown field and runs
/// [`PrivilegedOp::validate`], so an op that fails it never exists as a value.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "op",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    try_from = "RawPrivilegedOp"
)]
pub enum PrivilegedOp {
    /// Trim the pacman package cache with `paccache`.
    PaccacheTrim {
        /// Versions of each installed package to keep, `0..=9`.
        keep: u8,
        /// Versions of each uninstalled package to keep, `0..=9` and at most
        /// `keep`.
        keep_uninstalled: u8,
    },
    /// Shrink the systemd journal to at most `max_size_bytes`.
    JournalVacuum {
        /// The size to vacuum down to, at least [`MIN_JOURNAL_SIZE_BYTES`].
        max_size_bytes: u64,
    },
    /// Remove orphaned pacman packages, by name, with `pacman -Rn`. Without
    /// `-s`, so only the listed packages go; the dependencies they orphan
    /// show up in the next Scan.
    ///
    /// [`PrivilegedOp::validate`] checks only the names' syntax. The helper
    /// must re-check the list against `pacman -Qdtq` before running it.
    RemoveOrphans {
        /// The package names, each matching `[a-z0-9@._+-]+` and not starting
        /// with `-` or `.`.
        packages: Vec<String>,
    },
    /// Uninstall system-wide Flatpak runtimes nothing uses.
    FlatpakUninstallUnused,
    /// Delete the core dumps kept by systemd-coredump.
    CoredumpClean,
    /// Delete snapper snapshots.
    SnapperDelete {
        /// The snapper config, matching `[A-Za-z0-9_-]+` and not starting with `-`.
        config: String,
        /// The snapshot numbers to delete, none of them `0`.
        ids: Vec<u32>,
    },
    /// Prune unused Docker data.
    DockerPrune {
        /// Also remove every image no container uses, not only dangling ones.
        all: bool,
    },
    /// List every snapper snapshot, or every btrfs snapshot when snapper is absent.
    /// Read-only. Takes no path: the helper discovers configs and mounts itself.
    SnapshotList,
    /// Read the btrfs qgroups of every mounted btrfs filesystem, when quotas are on.
    /// Read-only. Never enables quotas.
    QgroupShow,
}

/// Why a [`PrivilegedOp`] failed [`PrivilegedOp::validate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpError {
    /// A paccache keep count outside `0..=9`.
    KeepOutOfRange(u8),
    /// A paccache `keep_uninstalled` above `keep`. The first pass, without
    /// `-u`, already trims uninstalled packages down to `keep`, so the second
    /// pass could never keep more of them than that.
    KeepUninstalledAboveKeep {
        /// The keep count for installed packages.
        keep: u8,
        /// The larger keep count asked for uninstalled packages.
        keep_uninstalled: u8,
    },
    /// A journal size under [`MIN_JOURNAL_SIZE_BYTES`].
    JournalSizeTooSmall(u64),
    /// [`PrivilegedOp::RemoveOrphans`] with no packages.
    NoPackages,
    /// A package name that is empty, starts with `-` or `.`, or has a
    /// disallowed character.
    InvalidPackageName(String),
    /// [`PrivilegedOp::SnapperDelete`] with no snapshot ids.
    NoSnapshots,
    /// A snapshot id of `0`, which is the live system and never deletable.
    SnapshotIdZero,
    /// A snapper config name that is empty, starts with `-` or has a disallowed character.
    InvalidConfigName(String),
}

/// The wire shape of [`PrivilegedOp`], which it deserialises through, so that
/// unknown fields are rejected and every op is validated. The field-less ops
/// are empty struct variants: serde ignores `deny_unknown_fields` on the unit
/// variant of an internally tagged enum.
#[derive(serde::Deserialize)]
#[serde(
    tag = "op",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum RawPrivilegedOp {
    PaccacheTrim { keep: u8, keep_uninstalled: u8 },
    JournalVacuum { max_size_bytes: u64 },
    RemoveOrphans { packages: Vec<String> },
    FlatpakUninstallUnused {},
    CoredumpClean {},
    SnapperDelete { config: String, ids: Vec<u32> },
    DockerPrune { all: bool },
    SnapshotList {},
    QgroupShow {},
}

impl TryFrom<RawPrivilegedOp> for PrivilegedOp {
    type Error = OpError;

    fn try_from(raw: RawPrivilegedOp) -> Result<Self, OpError> {
        let op = match raw {
            RawPrivilegedOp::PaccacheTrim {
                keep,
                keep_uninstalled,
            } => Self::PaccacheTrim {
                keep,
                keep_uninstalled,
            },
            RawPrivilegedOp::JournalVacuum { max_size_bytes } => {
                Self::JournalVacuum { max_size_bytes }
            }
            RawPrivilegedOp::RemoveOrphans { packages } => Self::RemoveOrphans { packages },
            RawPrivilegedOp::FlatpakUninstallUnused {} => Self::FlatpakUninstallUnused,
            RawPrivilegedOp::CoredumpClean {} => Self::CoredumpClean,
            RawPrivilegedOp::SnapperDelete { config, ids } => Self::SnapperDelete { config, ids },
            RawPrivilegedOp::DockerPrune { all } => Self::DockerPrune { all },
            RawPrivilegedOp::SnapshotList {} => Self::SnapshotList,
            RawPrivilegedOp::QgroupShow {} => Self::QgroupShow,
        };
        op.validate()?;
        Ok(op)
    }
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeepOutOfRange(k) => write!(f, "keep count {k} is outside 0..=9"),
            Self::KeepUninstalledAboveKeep {
                keep,
                keep_uninstalled,
            } => write!(
                f,
                "keep count {keep_uninstalled} for uninstalled packages is above keep count {keep}"
            ),
            Self::JournalSizeTooSmall(n) => write!(
                f,
                "journal size {n} bytes is under the minimum of {MIN_JOURNAL_SIZE_BYTES}"
            ),
            Self::NoPackages => write!(f, "no packages to remove"),
            Self::InvalidPackageName(p) => write!(f, "invalid package name {p:?}"),
            Self::NoSnapshots => write!(f, "no snapshots to delete"),
            Self::SnapshotIdZero => write!(f, "snapshot 0 is the live system"),
            Self::InvalidConfigName(c) => write!(f, "invalid snapper config name {c:?}"),
        }
    }
}

impl std::error::Error for OpError {}

impl PrivilegedOp {
    /// Checks the op's arguments, so nothing out of range or able to pass as
    /// an option reaches root.
    pub fn validate(&self) -> Result<(), OpError> {
        match self {
            Self::PaccacheTrim {
                keep,
                keep_uninstalled,
            } => {
                for k in [*keep, *keep_uninstalled] {
                    if !(0..=9).contains(&k) {
                        return Err(OpError::KeepOutOfRange(k));
                    }
                }
                if keep_uninstalled > keep {
                    return Err(OpError::KeepUninstalledAboveKeep {
                        keep: *keep,
                        keep_uninstalled: *keep_uninstalled,
                    });
                }
                Ok(())
            }
            Self::JournalVacuum { max_size_bytes } => {
                if *max_size_bytes < MIN_JOURNAL_SIZE_BYTES {
                    return Err(OpError::JournalSizeTooSmall(*max_size_bytes));
                }
                Ok(())
            }
            Self::RemoveOrphans { packages } => {
                if packages.is_empty() {
                    return Err(OpError::NoPackages);
                }
                match packages.iter().find(|p| !is_valid_package_name(p)) {
                    Some(bad) => Err(OpError::InvalidPackageName(bad.clone())),
                    None => Ok(()),
                }
            }
            Self::SnapperDelete { config, ids } => {
                if !is_valid_config_name(config) {
                    return Err(OpError::InvalidConfigName(config.clone()));
                }
                if ids.is_empty() {
                    return Err(OpError::NoSnapshots);
                }
                if ids.contains(&0) {
                    return Err(OpError::SnapshotIdZero);
                }
                Ok(())
            }
            Self::FlatpakUninstallUnused
            | Self::CoredumpClean
            | Self::DockerPrune { .. }
            | Self::SnapshotList
            | Self::QgroupShow => Ok(()),
        }
    }

    /// Whether this op only reads: [`PrivilegedOp::SnapshotList`] and
    /// [`PrivilegedOp::QgroupShow`]. Every other op is an action op.
    pub fn is_query(&self) -> bool {
        match self {
            Self::SnapshotList | Self::QgroupShow => true,
            Self::PaccacheTrim { .. }
            | Self::JournalVacuum { .. }
            | Self::RemoveOrphans { .. }
            | Self::FlatpakUninstallUnused
            | Self::CoredumpClean
            | Self::SnapperDelete { .. }
            | Self::DockerPrune { .. } => false,
        }
    }

    /// The argv of every action op, in order. Each begins with an absolute
    /// `/usr/bin/…` path; nothing is run through a shell. This is the single
    /// source both the Step preview and the helper use.
    ///
    /// Query ops ([`PrivilegedOp::is_query`]) render none: the helper builds
    /// their argvs itself, after discovering configs and mounts as root.
    ///
    /// [`PrivilegedOp::PaccacheTrim`] renders two argvs, because `paccache`
    /// cannot apply both keep counts in one call.
    pub fn commands(&self) -> Vec<Vec<String>> {
        match self {
            Self::PaccacheTrim {
                keep,
                keep_uninstalled,
            } => vec![
                argv(&["/usr/bin/paccache", "-r", "-k"], [keep.to_string()]),
                argv(
                    &["/usr/bin/paccache", "-r", "-u", "-k"],
                    [keep_uninstalled.to_string()],
                ),
            ],
            Self::JournalVacuum { max_size_bytes } => vec![argv(
                &["/usr/bin/journalctl"],
                [format!("--vacuum-size={max_size_bytes}")],
            )],
            Self::RemoveOrphans { packages } => vec![argv(
                &["/usr/bin/pacman", "-Rn", "--noconfirm", "--"],
                packages.iter().cloned(),
            )],
            Self::FlatpakUninstallUnused => vec![argv(
                &[
                    "/usr/bin/flatpak",
                    "uninstall",
                    "--system",
                    "--unused",
                    "--noninteractive",
                ],
                [],
            )],
            Self::CoredumpClean => vec![argv(
                &[
                    "/usr/bin/find",
                    "/var/lib/systemd/coredump",
                    "-xdev",
                    "-mindepth",
                    "1",
                    "-maxdepth",
                    "1",
                    "-type",
                    "f",
                    "-name",
                    "core.*",
                    "-delete",
                ],
                [],
            )],
            Self::SnapperDelete { config, ids } => vec![argv(
                &["/usr/bin/snapper", "--config", config.as_str(), "delete"],
                ids.iter().map(u32::to_string),
            )],
            Self::DockerPrune { all } => {
                let all = all.then(|| "--all".to_string());
                vec![argv(
                    &["/usr/bin/docker", "system", "prune", "--force"],
                    all,
                )]
            }
            Self::SnapshotList | Self::QgroupShow => vec![],
        }
    }

    /// The first argv of [`PrivilegedOp::commands`]: preview only — never
    /// execute; run every argv of [`PrivilegedOp::commands`].
    /// [`PrivilegedOp::PaccacheTrim`] has two, and this drops the second.
    #[doc(hidden)]
    pub fn command(&self) -> Vec<String> {
        self.commands().into_iter().next().unwrap_or_default()
    }
}

/// A fixed argv prefix followed by the op's own arguments.
fn argv(fixed: &[&str], rest: impl IntoIterator<Item = String>) -> Vec<String> {
    fixed.iter().map(|s| s.to_string()).chain(rest).collect()
}

/// `[a-z0-9@._+-]+`, not starting with `-` or `.`, as pacman requires.
fn is_valid_package_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "@._+-".contains(c))
}

/// `[A-Za-z0-9_-]+`, not starting with `-`. Stricter than the character
/// class alone, so a config name can never pass as an option.
pub fn is_valid_config_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_of_every_variant() -> Vec<PrivilegedOp> {
        vec![
            PrivilegedOp::PaccacheTrim {
                keep: 1,
                keep_uninstalled: 0,
            },
            PrivilegedOp::JournalVacuum {
                max_size_bytes: 500 * 1024 * 1024,
            },
            PrivilegedOp::RemoveOrphans {
                packages: vec!["libfoo".into(), "python-bar".into()],
            },
            PrivilegedOp::FlatpakUninstallUnused,
            PrivilegedOp::CoredumpClean,
            PrivilegedOp::SnapperDelete {
                config: "root".into(),
                ids: vec![12, 13],
            },
            PrivilegedOp::DockerPrune { all: true },
            PrivilegedOp::SnapshotList,
            PrivilegedOp::QgroupShow,
        ]
    }

    fn orphans(names: &[&str]) -> PrivilegedOp {
        PrivilegedOp::RemoveOrphans {
            packages: names.iter().map(|n| n.to_string()).collect(),
        }
    }

    fn snapper(config: &str, ids: &[u32]) -> PrivilegedOp {
        PrivilegedOp::SnapperDelete {
            config: config.into(),
            ids: ids.to_vec(),
        }
    }

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn validate_accepts_a_valid_op_of_every_variant() {
        for op in one_of_every_variant() {
            assert_eq!(op.validate(), Ok(()), "{op:?}");
        }
        assert_eq!(
            orphans(&["lib32-gcc-libs", "gtk+", "foo@1.2_x"]).validate(),
            Ok(())
        );
        assert_eq!(snapper("home_2-B", &[1]).validate(), Ok(()));
    }

    #[test]
    fn validate_rejects_a_package_name_starting_with_a_dash() {
        assert_eq!(
            orphans(&["ok", "-Rdd"]).validate(),
            Err(OpError::InvalidPackageName("-Rdd".into()))
        );
    }

    #[test]
    fn validate_rejects_an_empty_package_list() {
        assert_eq!(orphans(&[]).validate(), Err(OpError::NoPackages));
    }

    #[test]
    fn validate_rejects_a_package_name_outside_the_allowed_characters() {
        for name in ["Foo", "foo bar", "foo/bar", "", ".", "..", ".hidden"] {
            assert_eq!(
                orphans(&[name]).validate(),
                Err(OpError::InvalidPackageName(name.into())),
                "{name:?}"
            );
        }
    }

    #[test]
    fn validate_rejects_snapshot_id_zero() {
        assert_eq!(
            snapper("root", &[3, 0]).validate(),
            Err(OpError::SnapshotIdZero)
        );
    }

    #[test]
    fn validate_rejects_an_empty_snapshot_list() {
        assert_eq!(snapper("root", &[]).validate(), Err(OpError::NoSnapshots));
    }

    #[test]
    fn validate_rejects_an_invalid_config_name() {
        for config in ["", "-x", "a/b"] {
            assert_eq!(
                snapper(config, &[1]).validate(),
                Err(OpError::InvalidConfigName(config.into())),
                "{config:?}"
            );
        }
    }

    #[test]
    fn validate_rejects_keep_ten() {
        let op = PrivilegedOp::PaccacheTrim {
            keep: 10,
            keep_uninstalled: 0,
        };
        assert_eq!(op.validate(), Err(OpError::KeepOutOfRange(10)));
    }

    #[test]
    fn validate_rejects_keep_uninstalled_ten() {
        let op = PrivilegedOp::PaccacheTrim {
            keep: 3,
            keep_uninstalled: 10,
        };
        assert_eq!(op.validate(), Err(OpError::KeepOutOfRange(10)));
    }

    #[test]
    fn validate_accepts_keep_zero_and_nine() {
        for (keep, keep_uninstalled) in [(0, 0), (9, 9), (9, 0), (3, 3)] {
            let op = PrivilegedOp::PaccacheTrim {
                keep,
                keep_uninstalled,
            };
            assert_eq!(op.validate(), Ok(()), "{op:?}");
        }
    }

    #[test]
    fn validate_rejects_keep_uninstalled_above_keep() {
        for (keep, keep_uninstalled) in [(1, 3), (0, 9)] {
            let op = PrivilegedOp::PaccacheTrim {
                keep,
                keep_uninstalled,
            };
            assert_eq!(
                op.validate(),
                Err(OpError::KeepUninstalledAboveKeep {
                    keep,
                    keep_uninstalled
                }),
                "{op:?}"
            );
        }
    }

    #[test]
    fn validate_rejects_a_journal_size_under_16_mib() {
        let op = PrivilegedOp::JournalVacuum {
            max_size_bytes: MIN_JOURNAL_SIZE_BYTES - 1,
        };
        assert_eq!(
            op.validate(),
            Err(OpError::JournalSizeTooSmall(MIN_JOURNAL_SIZE_BYTES - 1))
        );
    }

    #[test]
    fn validate_accepts_a_journal_size_of_exactly_16_mib() {
        let op = PrivilegedOp::JournalVacuum {
            max_size_bytes: MIN_JOURNAL_SIZE_BYTES,
        };
        assert_eq!(op.validate(), Ok(()));
    }

    #[test]
    fn commands_render_the_expected_argv() {
        let cases = [
            (
                PrivilegedOp::PaccacheTrim {
                    keep: 1,
                    keep_uninstalled: 0,
                },
                vec![
                    argv(&["/usr/bin/paccache", "-r", "-k", "1"]),
                    argv(&["/usr/bin/paccache", "-r", "-u", "-k", "0"]),
                ],
            ),
            (
                PrivilegedOp::JournalVacuum {
                    max_size_bytes: 524_288_000,
                },
                vec![argv(&["/usr/bin/journalctl", "--vacuum-size=524288000"])],
            ),
            (
                orphans(&["libfoo", "python-bar"]),
                vec![argv(&[
                    "/usr/bin/pacman",
                    "-Rn",
                    "--noconfirm",
                    "--",
                    "libfoo",
                    "python-bar",
                ])],
            ),
            (
                PrivilegedOp::FlatpakUninstallUnused,
                vec![argv(&[
                    "/usr/bin/flatpak",
                    "uninstall",
                    "--system",
                    "--unused",
                    "--noninteractive",
                ])],
            ),
            (
                PrivilegedOp::CoredumpClean,
                vec![argv(&[
                    "/usr/bin/find",
                    "/var/lib/systemd/coredump",
                    "-xdev",
                    "-mindepth",
                    "1",
                    "-maxdepth",
                    "1",
                    "-type",
                    "f",
                    "-name",
                    "core.*",
                    "-delete",
                ])],
            ),
            (
                snapper("root", &[12, 13]),
                vec![argv(&[
                    "/usr/bin/snapper",
                    "--config",
                    "root",
                    "delete",
                    "12",
                    "13",
                ])],
            ),
            (
                PrivilegedOp::DockerPrune { all: false },
                vec![argv(&["/usr/bin/docker", "system", "prune", "--force"])],
            ),
            (
                PrivilegedOp::DockerPrune { all: true },
                vec![argv(&[
                    "/usr/bin/docker",
                    "system",
                    "prune",
                    "--force",
                    "--all",
                ])],
            ),
        ];
        for (op, expected) in cases {
            assert_eq!(op.commands(), expected, "{op:?}");
        }
    }

    #[test]
    fn query_ops_render_no_argv() {
        for op in [PrivilegedOp::SnapshotList, PrivilegedOp::QgroupShow] {
            assert_eq!(op.commands(), Vec::<Vec<String>>::new(), "{op:?}");
            assert_eq!(op.command(), Vec::<String>::new(), "{op:?}");
        }
    }

    #[test]
    fn is_query_is_true_only_for_the_two_query_ops() {
        for op in one_of_every_variant() {
            let expected = matches!(op, PrivilegedOp::SnapshotList | PrivilegedOp::QgroupShow);
            assert_eq!(op.is_query(), expected, "{op:?}");
        }
    }

    #[test]
    fn command_starts_with_an_absolute_path_for_every_variant() {
        // Query ops render no argv; the helper builds theirs after discovery.
        for op in one_of_every_variant()
            .into_iter()
            .filter(|op| !op.is_query())
        {
            let commands = op.commands();
            assert!(!commands.is_empty(), "{op:?} renders no argv");
            for argv in commands {
                let program = argv.first().map(String::as_str).unwrap_or("");
                assert!(program.starts_with("/usr/bin/"), "{op:?}: {argv:?}");
            }
            assert!(op.command()[0].starts_with("/usr/bin/"), "{op:?}");
        }
    }

    #[test]
    fn command_is_the_first_of_commands() {
        // Query ops render no argv, so they have no first one.
        for op in one_of_every_variant()
            .into_iter()
            .filter(|op| !op.is_query())
        {
            assert_eq!(op.command(), op.commands()[0], "{op:?}");
        }
    }

    #[test]
    fn serde_round_trips_every_variant() {
        for op in one_of_every_variant() {
            let json = serde_json::to_string(&op).unwrap();
            let back: PrivilegedOp = serde_json::from_str(&json).unwrap();
            assert_eq!(back, op, "{json}");
        }
    }

    #[test]
    fn serialises_to_the_pinned_json_shape() {
        let cases = [
            (
                PrivilegedOp::PaccacheTrim {
                    keep: 1,
                    keep_uninstalled: 0,
                },
                r#"{"op":"paccache-trim","keep":1,"keepUninstalled":0}"#,
            ),
            (
                PrivilegedOp::JournalVacuum {
                    max_size_bytes: 524_288_000,
                },
                r#"{"op":"journal-vacuum","maxSizeBytes":524288000}"#,
            ),
            (
                PrivilegedOp::FlatpakUninstallUnused,
                r#"{"op":"flatpak-uninstall-unused"}"#,
            ),
            (PrivilegedOp::SnapshotList, r#"{"op":"snapshot-list"}"#),
            (PrivilegedOp::QgroupShow, r#"{"op":"qgroup-show"}"#),
        ];
        for (op, json) in cases {
            assert_eq!(serde_json::to_string(&op).unwrap(), json);
        }
    }

    #[test]
    fn query_ops_round_trip_through_their_pinned_json() {
        for (json, op) in [
            (r#"{"op":"snapshot-list"}"#, PrivilegedOp::SnapshotList),
            (r#"{"op":"qgroup-show"}"#, PrivilegedOp::QgroupShow),
        ] {
            let parsed: PrivilegedOp = serde_json::from_str(json).unwrap();
            assert_eq!(parsed, op, "{json}");
            assert_eq!(serde_json::to_string(&parsed).unwrap(), json);
        }
    }

    #[test]
    fn deserialising_rejects_an_op_that_fails_validate() {
        let cases = [
            (
                r#"{"op":"snapper-delete","config":"root","ids":[0]}"#,
                OpError::SnapshotIdZero,
            ),
            (
                r#"{"op":"remove-orphans","packages":["-Rdd"]}"#,
                OpError::InvalidPackageName("-Rdd".into()),
            ),
            (
                r#"{"op":"paccache-trim","keep":10,"keepUninstalled":0}"#,
                OpError::KeepOutOfRange(10),
            ),
        ];
        for (json, error) in cases {
            let err = serde_json::from_str::<PrivilegedOp>(json).unwrap_err();
            assert!(
                err.to_string().contains(&error.to_string()),
                "{json}: {err}"
            );
        }
    }

    #[test]
    fn deserialising_rejects_an_unknown_field() {
        for json in [
            r#"{"op":"coredump-clean","x":1}"#,
            r#"{"op":"flatpak-uninstall-unused","path":"/"}"#,
            r#"{"op":"docker-prune","all":true,"path":"/"}"#,
            r#"{"op":"journal-vacuum","maxSizeBytes":524288000,"max_size_bytes":1}"#,
            r#"{"op":"snapshot-list","path":"/"}"#,
            r#"{"op":"qgroup-show","path":"/"}"#,
            r#"{"op":"qgroup-show","mount":"/"}"#,
        ] {
            assert!(
                serde_json::from_str::<PrivilegedOp>(json).is_err(),
                "{json}"
            );
        }
    }

    #[test]
    fn deserialising_rejects_an_unknown_op() {
        assert!(serde_json::from_str::<PrivilegedOp>(r#"{"op":"rm-rf"}"#).is_err());
    }

    #[test]
    fn no_variant_serialises_a_path() {
        fn assert_no_slash(value: &serde_json::Value, op: &PrivilegedOp) {
            match value {
                serde_json::Value::String(s) => assert!(!s.contains('/'), "{op:?}: {s:?}"),
                serde_json::Value::Array(items) => {
                    items.iter().for_each(|v| assert_no_slash(v, op));
                }
                serde_json::Value::Object(map) => {
                    map.values().for_each(|v| assert_no_slash(v, op));
                }
                _ => {}
            }
        }
        for op in one_of_every_variant() {
            assert_eq!(op.validate(), Ok(()), "{op:?}");
            assert_no_slash(&serde_json::to_value(&op).unwrap(), &op);
        }
    }
}
