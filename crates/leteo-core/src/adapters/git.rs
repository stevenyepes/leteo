//! The parsers for the small git files a Scan reads: the `.git` file of a
//! linked worktree, and the last line of a reflog (`logs/HEAD`); and for what
//! git prints about an agent worktree: its status and its repository's
//! worktrees.
//!
//! They only turn text and paths into values. The engine reads the files,
//! bounded, and resolves a relative `gitdir` against the directory that holds
//! the `.git` file before it asks [`main_repo`].

use std::path::{Path, PathBuf};

/// The path in the `.git` file of a linked worktree, as written.
///
/// Only the first line is read, and it must start with `gitdir: `. The path
/// after it is returned without its line ending and may be relative. A
/// missing prefix or an empty path gives `None`.
pub fn gitdir(text: &str) -> Option<&str> {
    let path = text
        .lines()
        .next()?
        .strip_prefix("gitdir: ")?
        .trim_end_matches(['\r', '\n']);
    (!path.is_empty()).then_some(path)
}

/// The last non-empty line of `text`, without its line ending.
///
/// A trailing newline is ignored, and text with no non-empty line gives
/// `None`.
pub fn last_line(text: &str) -> Option<&str> {
    text.lines().rev().find(|line| !line.trim().is_empty())
}

/// The commit time, in Unix seconds, of one reflog line.
///
/// A line reads `<old> <new> <name> <<email>> <seconds> <timezone>\t<message>`.
/// The seconds are the field right after the last `>` before the first tab,
/// so a name with spaces, or a `>` in the message, does not move it. A line
/// in any other shape gives `None`.
pub fn reflog_time(line: &str) -> Option<i64> {
    let header = line.split('\t').next()?;
    let (_, after_email) = header.rsplit_once('>')?;
    let seconds = after_email.split_whitespace().next()?;
    if !seconds.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    seconds.parse().ok()
}

/// The main repository of a linked worktree, from its `gitdir`.
///
/// `<main>/.git/worktrees/<name>` gives `<main>`. Any other path, including
/// one whose `<main>` would be empty, gives `None`.
pub fn main_repo(gitdir: &Path) -> Option<PathBuf> {
    gitdir.file_name()?;
    let worktrees = gitdir.parent()?;
    if worktrees.file_name()? != "worktrees" {
        return None;
    }
    let dot_git = worktrees.parent()?;
    if dot_git.file_name()? != ".git" {
        return None;
    }
    let main = dot_git.parent()?;
    (!main.as_os_str().is_empty()).then(|| main.to_path_buf())
}

/// What `git status --porcelain=v2 --branch --ignored -z` says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// The commit checked out; `None` before the first commit.
    pub head: Option<String>,
    /// The branch checked out; `None` for a detached HEAD.
    pub branch: Option<String>,
    /// Whether anything is changed, staged, unmerged or untracked.
    pub dirty: bool,
    /// The ignored paths as git prints them: relative, and a folder ignored
    /// whole as one entry ending in `/`.
    pub ignored: Vec<String>,
}

/// Parses `git status --porcelain=v2 --branch --ignored -z`. `None` when a
/// record is not one the format has, or a branch header is missing: what is
/// not understood must never read as clean.
pub fn status(text: &str) -> Option<Status> {
    let mut status = Status::default();
    let (mut saw_head, mut saw_branch) = (false, false);
    let mut records = text.split_terminator('\0');
    while let Some(record) = records.next() {
        let (kind, rest) = record.split_once(' ')?;
        match kind {
            "#" => {
                if let Some(oid) = rest.strip_prefix("branch.oid ") {
                    saw_head = true;
                    status.head = (oid != "(initial)").then(|| oid.to_owned());
                } else if let Some(name) = rest.strip_prefix("branch.head ") {
                    saw_branch = true;
                    status.branch = (name != "(detached)").then(|| name.to_owned());
                }
            }
            "!" => status.ignored.push(rest.to_owned()),
            "1" | "u" | "?" => status.dirty = true,
            "2" => {
                status.dirty = true;
                // A rename's old path is a record of its own.
                records.next()?;
            }
            _ => return None,
        }
    }
    (saw_head && saw_branch).then_some(status)
}

/// One worktree `git worktree list --porcelain -z` lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedWorktree {
    /// Its root.
    pub path: PathBuf,
    /// Whether it is locked.
    pub locked: bool,
}

/// Parses `git worktree list --porcelain -z`, the main worktree first.
pub fn worktree_list(text: &str) -> Vec<ListedWorktree> {
    let mut listed: Vec<ListedWorktree> = Vec::new();
    for line in text.split('\0') {
        if let Some(path) = line.strip_prefix("worktree ") {
            listed.push(ListedWorktree {
                path: PathBuf::from(path),
                locked: false,
            });
        } else if line == "locked" || line.starts_with("locked ") {
            if let Some(last) = listed.last_mut() {
                last.locked = true;
            }
        }
    }
    listed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reads_the_branch_changes_and_ignored_paths() {
        let clean =
            "# branch.oid abc\0# branch.head feat/x\0# branch.ab +1 -0\0! .env\0! target/\0";
        assert_eq!(
            status(clean),
            Some(Status {
                head: Some("abc".into()),
                branch: Some("feat/x".into()),
                dirty: false,
                ignored: vec![".env".into(), "target/".into()],
            })
        );
        let head = "# branch.oid abc\0# branch.head (detached)\0";
        assert_eq!(status(head).and_then(|s| s.branch), None);
        for change in [
            "1 .M N... 100644 100644 100644 a a f\0",
            "u UU N... 1 2 3 4 a b c f\0",
            "? new.txt\0",
            // The old path of a rename must not read as an ignored file.
            "2 R. N... 100644 100644 100644 a a R100 new\0! old\0",
        ] {
            let read = status(&format!("{head}{change}")).unwrap();
            assert!(read.dirty, "{change:?}");
            assert!(read.ignored.is_empty(), "{change:?}");
        }
        let unborn = status("# branch.oid (initial)\0# branch.head main\0").unwrap();
        assert_eq!(unborn.head, None);
    }

    #[test]
    fn a_status_that_is_not_understood_is_none_never_clean() {
        for text in [
            "",
            "garbage",
            "# branch.oid abc\0",
            "# branch.head main\0",
            "# branch.oid abc\0# branch.head main\0x y\0",
        ] {
            assert_eq!(status(text), None, "{text:?}");
        }
    }

    #[test]
    fn worktree_list_reads_each_path_and_lock() {
        let text = "worktree /r\0HEAD a\0branch refs/heads/main\0\0\
                    worktree /r/w t\0HEAD b\0detached\0locked in use\0\0\
                    worktree /r/x\0HEAD c\0detached\0locked\0\0";
        let read: Vec<_> = worktree_list(text)
            .into_iter()
            .map(|w| (w.path.display().to_string(), w.locked))
            .collect();
        assert_eq!(
            read,
            [
                ("/r".to_string(), false),
                ("/r/w t".to_string(), true),
                ("/r/x".to_string(), true)
            ]
        );
    }

    #[test]
    fn a_worktree_git_file_yields_its_gitdir() {
        let cases = [
            ("gitdir: /r/.git/worktrees/x\n", Some("/r/.git/worktrees/x")),
            ("gitdir: /r/.git/worktrees/x", Some("/r/.git/worktrees/x")),
            (
                "gitdir: /r/.git/worktrees/x\r\n",
                Some("/r/.git/worktrees/x"),
            ),
            (
                "gitdir: ../r/.git/worktrees/x\n",
                Some("../r/.git/worktrees/x"),
            ),
            (
                "gitdir: /r/.git/worktrees/my tree\n",
                Some("/r/.git/worktrees/my tree"),
            ),
            (
                "gitdir: /r/.git/worktrees/x\nextra\n",
                Some("/r/.git/worktrees/x"),
            ),
            ("", None),
            ("\n", None),
            ("gitdir: \n", None),
            ("gitdir:\n", None),
            ("gitdir: \r\n", None),
            ("ref: refs/heads/main\n", None),
            ("/r/.git/worktrees/x\n", None),
            ("\ngitdir: /r/.git/worktrees/x\n", None),
            ("\u{0}\u{1}garbage", None),
        ];
        for (case, expected) in cases {
            assert_eq!(gitdir(case), expected, "{case:?}");
        }
    }

    #[test]
    fn the_reflog_line_yields_its_commit_time() {
        let old = "0000000000000000000000000000000000000000";
        let new = "3f2a9c1e5b7d4a6f8e0c2b4d6f8a0c2e4b6d8f0a";
        let cases = [
            (
                format!("{old} {new} Steven Yepes <s@example.com> 1712345678 +0200\tcommit: add x"),
                Some(1_712_345_678),
            ),
            (
                format!("{old} {new} A B C <a@b> 1700000000 -0500\tcheckout: moving from a to b"),
                Some(1_700_000_000),
            ),
            (
                format!("{old} {new} Ann <a@b> 1700000000 +0000\tcommit: x > y <z> 5"),
                Some(1_700_000_000),
            ),
            (
                format!("{old} {new} Ann <a@b> 1700000000 +0000"),
                Some(1_700_000_000),
            ),
            (format!("{old} {new} Ann <a@b> +0000\tcommit: x"), None),
            (format!("{old} {new} Ann <a@b>\tcommit: x"), None),
            (
                format!("{old} {new} Ann a@b 1700000000 +0000\tcommit: x"),
                None,
            ),
            (format!("{old} {new} Ann a@b\tcommit: <x> 1700000000"), None),
            (format!("{old} {new} Ann <a@b> 17000x0000 +0000\tx"), None),
            (format!("{old} {new} Ann <a@b> -1700000000 +0000\tx"), None),
            (String::new(), None),
            ("garbage".to_string(), None),
        ];
        for (case, expected) in &cases {
            assert_eq!(reflog_time(case), *expected, "{case:?}");
        }

        let last = format!("{old} {new} Ann <a@b> 1700000001 +0000\tcommit: second");
        let log = format!("{old} {new} Ann <a@b> 1700000000 +0000\tcommit: first\n{last}\n");
        assert_eq!(last_line(&log), Some(last.as_str()));
        assert_eq!(last_line(&log).and_then(reflog_time), Some(1_700_000_001));
        assert_eq!(last_line("only line"), Some("only line"));
        assert_eq!(last_line("a\nb\n\n\n"), Some("b"));
        assert_eq!(last_line("a\r\nb\r\n"), Some("b"));
        assert_eq!(last_line(""), None);
        assert_eq!(last_line("\n\n"), None);
    }

    #[test]
    fn main_repo_strips_the_worktrees_suffix() {
        let cases = [
            ("/r/.git/worktrees/x", Some("/r")),
            (
                "/home/u/code/app/.git/worktrees/feat-1",
                Some("/home/u/code/app"),
            ),
            ("/r/.git/worktrees/x/", Some("/r")),
            ("/.git/worktrees/x", Some("/")),
            ("/r/.git/worktrees", None),
            ("/r/.git/worktrees/", None),
            ("/r/.git/modules/x", None),
            ("/r/git/worktrees/x", None),
            ("/r/.git/worktrees/x/y", None),
            ("/r/.git/worktrees/..", None),
            (".git/worktrees/x", None),
            ("/r/.git", None),
            ("", None),
        ];
        for (case, expected) in cases {
            assert_eq!(
                main_repo(Path::new(case)),
                expected.map(PathBuf::from),
                "{case:?}"
            );
        }
    }
}
