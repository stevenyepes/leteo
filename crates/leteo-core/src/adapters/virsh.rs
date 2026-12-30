//! The parser for what `virsh vol-list` prints.
//!
//! The libvirt [session pass](crate::detectors::libvirt::session) asks
//! whether an image file is a volume of the session's default pool, as
//! `virsh --connect qemu:///session -q vol-list --pool default` lists them:
//! one row per volume, its name, padding spaces, then its absolute path. A
//! name may hold spaces, so a row is never split; a file is a volume when a
//! row ends in whitespace followed by exactly its path.

use std::path::Path;

/// Whether `path` is one of the volumes in `stdout`, the output of
/// `virsh -q vol-list`.
///
/// A row matches when, with its trailing whitespace dropped, it ends in
/// whitespace and then exactly `path`, after a non-blank name. So a path that
/// is only a prefix or a suffix of a listed one does not match. A path that is
/// not absolute, not valid UTF-8, or that begins or ends in whitespace never
/// matches.
pub fn is_volume(stdout: &str, path: &Path) -> bool {
    let Some(path) = path.to_str() else {
        return false;
    };
    if !path.starts_with('/') || path.trim_end() != path {
        return false;
    }
    stdout.lines().any(|line| {
        line.trim_end()
            .strip_suffix(path)
            .and_then(|name| name.strip_suffix(char::is_whitespace))
            .is_some_and(|name| !name.trim().is_empty())
    })
}

/// Whether `path`, which [`is_volume`] did not find in `stdout`, may still be
/// one of its volumes under another spelling: some row's path has the same
/// file name, as when the pool reaches the directory through a symlink, or
/// `path` ends in whitespace, which a padded row cannot show.
pub fn may_be_volume(stdout: &str, path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return true;
    };
    let ending = format!("/{name}");
    name.trim_end() != name
        || stdout
            .lines()
            .any(|line| line.trim_end().ends_with(&ending))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written in the shape `virsh -q vol-list` prints; not captured from
    // a real virsh.
    const VOL_LIST: &str = include_str!("fixtures/virsh-vol-list.txt");
    const IMAGES: &str = "/home/ana/.local/share/libvirt/images";

    fn listed(name: &str) -> bool {
        is_volume(VOL_LIST, &Path::new(IMAGES).join(name))
    }

    #[test]
    fn every_listed_volume_matches_by_its_exact_path() {
        assert!(listed("arch.qcow2"));
        assert!(listed("win 11.qcow2"));
    }

    #[test]
    fn a_path_that_is_a_prefix_or_suffix_of_a_listed_one_does_not_match() {
        assert!(!listed("arch.qcow"));
        assert!(!listed("11.qcow2"));
        assert!(!is_volume(
            VOL_LIST,
            Path::new("/ana/.local/share/libvirt/images/arch.qcow2")
        ));
        assert!(!is_volume(
            " a /images/arch.qcow2.bak\n",
            Path::new("/images/arch.qcow2")
        ));
    }

    #[test]
    fn a_file_not_listed_does_not_match() {
        assert!(!listed("debian.qcow2"));
        assert!(!is_volume("", Path::new("/images/arch.qcow2")));
    }

    #[test]
    fn a_row_without_a_name_does_not_match() {
        assert!(!is_volume(
            "   /images/arch.qcow2\n",
            Path::new("/images/arch.qcow2")
        ));
        assert!(!is_volume(
            "/images/arch.qcow2\n",
            Path::new("/images/arch.qcow2")
        ));
    }

    #[test]
    fn a_relative_or_padded_path_never_matches() {
        assert!(!is_volume(" a  arch.qcow2\n", Path::new("arch.qcow2")));
        assert!(!is_volume(" a  /x \n", Path::new("/x ")));
    }

    #[test]
    fn a_file_named_like_a_volume_elsewhere_may_be_one() {
        let list = " arch.qcow2   /srv/ana/images/arch.qcow2\n";
        assert!(may_be_volume(
            list,
            Path::new("/home/ana/images/arch.qcow2")
        ));
        assert!(!may_be_volume(list, Path::new("/home/ana/images/h.qcow2")));
        assert!(!may_be_volume("", Path::new("/home/ana/images/arch.qcow2")));
        assert!(may_be_volume("", Path::new("/home/ana/images/arch ")));
    }
}
