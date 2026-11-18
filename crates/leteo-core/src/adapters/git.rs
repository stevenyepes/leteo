//! The parsers for the small git files a Scan reads: the `.git` file of a
//! linked worktree, and the last line of a reflog (`logs/HEAD`).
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

#[cfg(test)]
mod tests {
    use super::*;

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
