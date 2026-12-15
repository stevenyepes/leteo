# Security policy

Leteo deletes files and runs a small set of operations as root through a polkit
helper, `leteo-helper`. A bug in what it shows, plans, deletes or runs as root is a
security bug. Please report it privately.

## Reporting a vulnerability

Use GitHub's private vulnerability reporting: open the repository's **Security** tab
and choose **Report a vulnerability**. Please don't open a public issue or pull request
for a security problem.

Include what you ran, what Leteo showed, and what it did instead, plus the Leteo
version (in the header) and your filesystem layout if it matters (btrfs subvolumes,
snapper, separate `/home`). You should hear back within a week. Leteo is maintained by
one person, so fixes are best effort, and you'll be credited in the advisory unless
you'd rather not be.

## What counts

In scope, for example:

- Anything deleted that the review sheet did not show with its exact command or path,
  or a path outside what was shown (symlink, mount or race tricks included).
- A Scan that crosses filesystems or follows symlinks.
- `leteo-helper` running an operation outside its closed allowlist, accepting a path or
  argument it should refuse, or being reachable without polkit authorization.
- Tampering with or bypassing the helper's root-owned audit log in `/var/log/leteo`.
- Leteo making any network request. It is designed to make none.

Out of scope: data a user explicitly selected and approved for removal, and issues in
polkit, pkexec or the tools Leteo calls (`pacman`, `docker`, `snapper`, …) unless Leteo
invokes them unsafely.

## Supported versions

Leteo is pre-release. Only the latest release, and `main`, get security fixes.
