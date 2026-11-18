//! The argvs and the stdout document of the read-only query ops,
//! [`PrivilegedOp::SnapshotList`](super::PrivilegedOp::SnapshotList) and
//! [`PrivilegedOp::QgroupShow`](super::PrivilegedOp::QgroupShow).
//!
//! The helper discovers configs and mounts as root, then builds each argv here,
//! so every command it captures is absolute and fixed in core. Each value is a
//! separate argv element and nothing goes through a shell. No argv here enables
//! quotas or otherwise changes a filesystem.

/// The columns `snapper list` prints, in order, for [`snapper_list_argv`].
pub const SNAPPER_LIST_COLUMNS: &str = "number,date,description,cleanup,type,pre-number";

/// The argv that lists every mounted btrfs filesystem with `findmnt`, in the
/// nine-column `-P -b` form the mount parser reads.
pub fn btrfs_mounts_argv() -> Vec<String> {
    argv(&[
        "/usr/bin/findmnt",
        "-P",
        "-b",
        "-t",
        "btrfs",
        "-o",
        "TARGET,SOURCE,FSTYPE,FSROOT,OPTIONS,UUID,SIZE,USED,AVAIL",
    ])
}

/// The argv that lists the snapshots of one snapper config as CSV. The caller
/// passes a name that already passed
/// [`is_valid_config_name`](super::is_valid_config_name).
pub fn snapper_list_argv(config: &str) -> Vec<String> {
    argv(&[
        "/usr/bin/snapper",
        "--csvout",
        "--config",
        config,
        "list",
        "--columns",
        SNAPPER_LIST_COLUMNS,
    ])
}

/// The argv that lists the snapshot subvolumes of the btrfs filesystem
/// mounted at `mount`.
pub fn btrfs_snapshot_list_argv(mount: &str) -> Vec<String> {
    argv(&["/usr/bin/btrfs", "subvolume", "list", "-s", mount])
}

/// The argv that reads the qgroups, in raw bytes with exclusive sizes, of the
/// btrfs filesystem mounted at `mount`. It only reads; it never enables quotas.
pub fn qgroup_show_argv(mount: &str) -> Vec<String> {
    argv(&["/usr/bin/btrfs", "qgroup", "show", "--raw", "-e", mount])
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

/// What [`PrivilegedOp::SnapshotList`](super::PrivilegedOp::SnapshotList)
/// writes to stdout: snapper's listings when snapper has a valid config, and
/// btrfs's otherwise.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "source",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum SnapshotListing {
    /// One listing per snapper config.
    Snapper {
        /// The configs, in sorted order.
        configs: Vec<ConfigListing>,
        /// The snapshots no config may delete: the running one and the
        /// default subvolume's.
        protected: ProtectedSnapshots,
    },
    /// One listing per mounted btrfs filesystem, the fallback without snapper.
    Btrfs {
        /// The filesystems, one per UUID.
        filesystems: Vec<FilesystemListing>,
    },
}

/// The snapper numbers mounted as `/` and set as the default subvolume, which
/// the helper's `snapper-delete` re-check refuses in every config.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ProtectedSnapshots {
    /// Both probes ran and parsed.
    Known {
        /// The snapper numbers mounted as `/`, from
        /// [`running_snapshots`](crate::adapters::snapshots::running_snapshots).
        running: Vec<u32>,
        /// The default subvolume's snapper number, or `None` when it is not a
        /// snapper snapshot, from
        /// [`default_snapshot`](crate::adapters::snapshots::default_snapshot).
        default: Option<u32>,
    },
    /// A probe failed or did not parse, so every snapshot is treated as
    /// protected.
    Unknown {
        /// Why, cut to a bounded length.
        reason: String,
    },
}

/// The `snapper list` output of one config.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigListing {
    /// The snapper config name.
    pub config: String,
    /// What [`snapper_list_argv`] printed for it.
    pub listing: Listing,
    /// The mount point the config snapshots, its `SUBVOLUME`, as
    /// [`config_subvolume`](crate::adapters::snapper::config_subvolume) reads
    /// it from the config file. `None` when the file cannot be read or the
    /// value is missing or malformed, and in a document from a helper that
    /// does not send it: then Leteo cannot tell which Volume it is on.
    #[serde(default)]
    pub subvolume: Option<String>,
}

/// The `btrfs subvolume list -s` output of one filesystem.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesystemListing {
    /// The mount point the filesystem was listed through.
    pub mount: String,
    /// The filesystem UUID.
    pub uuid: String,
    /// What [`btrfs_snapshot_list_argv`] printed for it.
    pub listing: Listing,
}

/// The raw result of one listing command.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Listing {
    /// The command exited 0.
    Listed {
        /// Its raw stdout, for the core parsers to read.
        output: String,
    },
    /// The command exited non-zero or was killed by a signal.
    Failed {
        /// Its exit code, or `None` when a signal ended it.
        status: Option<i32>,
        /// Its stderr, cut to a bounded length.
        stderr: String,
    },
}

/// What [`PrivilegedOp::QgroupShow`](super::PrivilegedOp::QgroupShow) writes
/// to stdout.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QgroupReading {
    /// One entry per mounted btrfs filesystem, one per UUID.
    pub filesystems: Vec<FilesystemQgroups>,
}

/// The qgroup reading of one btrfs filesystem.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesystemQgroups {
    /// The mount point the filesystem was read through.
    pub mount: String,
    /// The filesystem UUID.
    pub uuid: String,
    /// Its quota state and, when quotas are on, the raw readings.
    pub quotas: Quotas,
}

/// The quota state of one btrfs filesystem, as read without changing it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Quotas {
    /// Quotas are not enabled, so there is nothing to read. Leteo never
    /// enables them.
    Off,
    /// Quotas are enabled.
    On {
        /// The raw stdout of [`qgroup_show_argv`].
        qgroups: String,
        /// The raw stdout of [`btrfs_snapshot_list_argv`], to map qgroups to
        /// snapshots.
        subvolumes: String,
        /// Whether btrfs reported the qgroup data as inconsistent.
        inconsistent: bool,
    },
    /// A capture failed: the qgroup read for a reason other than quotas
    /// being off, or the snapshot listing that follows it exited non-zero.
    Failed {
        /// Which of the two captures failed.
        capture: QuotaCapture,
        /// Its exit code, or `None` when a signal ended it.
        status: Option<i32>,
        /// Its stderr, cut to a bounded length.
        stderr: String,
    },
}

/// The capture a [`Quotas::Failed`] names, after the [`Quotas::On`] field it
/// would have filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QuotaCapture {
    /// The [`qgroup_show_argv`] capture.
    Qgroups,
    /// The [`btrfs_snapshot_list_argv`] capture.
    Subvolumes,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::PrivilegedOp;

    fn strings(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| p.to_string()).collect()
    }

    fn every_builder_argv() -> Vec<Vec<String>> {
        vec![
            btrfs_mounts_argv(),
            snapper_list_argv("root"),
            btrfs_snapshot_list_argv("/"),
            qgroup_show_argv("/"),
        ]
    }

    fn one_of_every_op() -> Vec<PrivilegedOp> {
        vec![
            PrivilegedOp::PaccacheTrim {
                keep: 1,
                keep_uninstalled: 0,
            },
            PrivilegedOp::JournalVacuum {
                max_size_bytes: 500 * 1024 * 1024,
            },
            PrivilegedOp::RemoveOrphans {
                packages: strings(&["libfoo", "python-bar"]),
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

    #[test]
    fn builders_render_the_pinned_argvs() {
        assert_eq!(
            btrfs_mounts_argv(),
            strings(&[
                "/usr/bin/findmnt",
                "-P",
                "-b",
                "-t",
                "btrfs",
                "-o",
                "TARGET,SOURCE,FSTYPE,FSROOT,OPTIONS,UUID,SIZE,USED,AVAIL",
            ])
        );
        assert_eq!(
            snapper_list_argv("root"),
            strings(&[
                "/usr/bin/snapper",
                "--csvout",
                "--config",
                "root",
                "list",
                "--columns",
                "number,date,description,cleanup,type,pre-number",
            ])
        );
        assert_eq!(
            btrfs_snapshot_list_argv("/"),
            strings(&["/usr/bin/btrfs", "subvolume", "list", "-s", "/"])
        );
        assert_eq!(
            qgroup_show_argv("/"),
            strings(&["/usr/bin/btrfs", "qgroup", "show", "--raw", "-e", "/"])
        );
    }

    #[test]
    fn every_builder_runs_an_absolute_usr_bin_path() {
        for argv in every_builder_argv() {
            assert!(argv[0].starts_with("/usr/bin/"), "{argv:?}");
        }
    }

    #[test]
    fn no_argv_enables_quotas_or_changes_a_filesystem() {
        const FORBIDDEN: [&str; 9] = [
            "enable",
            "disable",
            "rescan",
            "--sync",
            "setup-quota",
            "create",
            "assign",
            "limit",
            "destroy",
        ];
        let op_argvs = one_of_every_op()
            .iter()
            .flat_map(PrivilegedOp::commands)
            .collect::<Vec<_>>();
        for argv in every_builder_argv().iter().chain(&op_argvs) {
            for token in argv {
                assert!(
                    !FORBIDDEN.contains(&token.as_str()),
                    "{token:?} in {argv:?}"
                );
            }
        }
    }

    fn assert_pinned<T>(value: &T, json: &str)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        assert_eq!(serde_json::to_string(value).unwrap(), json);
        assert_eq!(&serde_json::from_str::<T>(json).unwrap(), value);
    }

    #[test]
    fn snapshot_listing_variants_have_pinned_json() {
        assert_pinned(
            &SnapshotListing::Snapper {
                configs: vec![ConfigListing {
                    config: "root".into(),
                    listing: Listing::Listed {
                        output: "number,date,description\n".into(),
                    },
                    subvolume: Some("/".into()),
                }],
                protected: ProtectedSnapshots::Known {
                    running: vec![],
                    default: None,
                },
            },
            r#"{"source":"snapper","configs":[{"config":"root","listing":{"state":"listed","output":"number,date,description\n"},"subvolume":"/"}],"protected":{"state":"known","running":[],"default":null}}"#,
        );
        assert_pinned(
            &SnapshotListing::Btrfs {
                filesystems: vec![FilesystemListing {
                    mount: "/".into(),
                    uuid: "0a1b".into(),
                    listing: Listing::Failed {
                        status: Some(1),
                        stderr: "ERROR: not a btrfs filesystem".into(),
                    },
                }],
            },
            r#"{"source":"btrfs","filesystems":[{"mount":"/","uuid":"0a1b","listing":{"state":"failed","status":1,"stderr":"ERROR: not a btrfs filesystem"}}]}"#,
        );
    }

    #[test]
    fn a_config_listing_without_a_subvolume_parses_as_unknown() {
        let listing: ConfigListing =
            serde_json::from_str(r#"{"config":"root","listing":{"state":"listed","output":""}}"#)
                .unwrap();
        assert_eq!(listing.subvolume, None);
        assert_pinned(
            &listing,
            r#"{"config":"root","listing":{"state":"listed","output":""},"subvolume":null}"#,
        );
    }

    #[test]
    fn protected_snapshots_variants_have_pinned_json() {
        assert_pinned(
            &ProtectedSnapshots::Known {
                running: vec![42],
                default: Some(7),
            },
            r#"{"state":"known","running":[42],"default":7}"#,
        );
        assert_pinned(
            &ProtectedSnapshots::Known {
                running: vec![],
                default: None,
            },
            r#"{"state":"known","running":[],"default":null}"#,
        );
        assert_pinned(
            &ProtectedSnapshots::Unknown {
                reason: "could not run btrfs: not found".into(),
            },
            r#"{"state":"unknown","reason":"could not run btrfs: not found"}"#,
        );
    }

    #[test]
    fn listing_variants_have_pinned_json() {
        assert_pinned(
            &Listing::Listed {
                output: "ID 256 gen 9 top level 5 path a\n".into(),
            },
            r#"{"state":"listed","output":"ID 256 gen 9 top level 5 path a\n"}"#,
        );
        assert_pinned(
            &Listing::Failed {
                status: Some(2),
                stderr: "boom".into(),
            },
            r#"{"state":"failed","status":2,"stderr":"boom"}"#,
        );
        assert_pinned(
            &Listing::Failed {
                status: None,
                stderr: String::new(),
            },
            r#"{"state":"failed","status":null,"stderr":""}"#,
        );
    }

    #[test]
    fn quotas_variants_have_pinned_json() {
        assert_pinned(&Quotas::Off, r#"{"state":"off"}"#);
        assert_pinned(
            &Quotas::On {
                qgroups: "0/256 16384 16384\n".into(),
                subvolumes: "ID 256 path a\n".into(),
                inconsistent: true,
            },
            r#"{"state":"on","qgroups":"0/256 16384 16384\n","subvolumes":"ID 256 path a\n","inconsistent":true}"#,
        );
        assert_pinned(
            &Quotas::Failed {
                capture: QuotaCapture::Qgroups,
                status: None,
                stderr: "killed".into(),
            },
            r#"{"state":"failed","capture":"qgroups","status":null,"stderr":"killed"}"#,
        );
        assert_pinned(
            &Quotas::Failed {
                capture: QuotaCapture::Subvolumes,
                status: Some(1),
                stderr: "ERROR\n".into(),
            },
            r#"{"state":"failed","capture":"subvolumes","status":1,"stderr":"ERROR\n"}"#,
        );
    }

    #[test]
    fn qgroup_reading_has_pinned_json() {
        assert_pinned(
            &QgroupReading {
                filesystems: vec![FilesystemQgroups {
                    mount: "/".into(),
                    uuid: "0a1b".into(),
                    quotas: Quotas::Off,
                }],
            },
            r#"{"filesystems":[{"mount":"/","uuid":"0a1b","quotas":{"state":"off"}}]}"#,
        );
    }
}
