#!/usr/bin/env bash
set -euo pipefail
#
# Checks the built .deb and .rpm before they are uploaded: each must carry the
# root helper, its polkit policy and the tmpfiles entry, and the helper must be
# a regular root:root file with mode 0755. The helper runs as root through
# pkexec, so a helper (or policy) that someone other than root can write is a
# local privilege escalation; and the app's probe refuses a helper that is not
# root-owned, so a package that ships one wrongly owned is a broken Gate.
#
# Usage:
#   scripts/check-bundle.sh                        # target/release/bundle/{deb,rpm}
#   scripts/check-bundle.sh --deb <file> --rpm <file>
#   CHECK_BUNDLE_DIR=<dir> scripts/check-bundle.sh # <dir>/{deb,rpm} instead
#
# Without --deb/--rpm, each bundle subdirectory must hold exactly one package.
# The name is globbed, never spelled out: main builds are versioned 0.1.0-N.
#
# Absent is not green: a missing tool, a glob that matches no package or more
# than one, and an empty listing all fail. build.yml runs this on the real
# packages; scripts/check-bundle.test.mjs probes it against stub tools.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUNDLE_DIR="${CHECK_BUNDLE_DIR:-$ROOT/target/release/bundle}"

HELPER=/usr/lib/leteo/leteo-helper
POLICY=/usr/share/polkit-1/actions/com.stvcloud.leteo.helper.policy
TMPFILES=/usr/lib/tmpfiles.d/leteo.conf

die() { printf '\033[1;31m✖ %s\033[0m\n' "$1" >&2; exit 1; }

DEB=""
RPM=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --deb) [ "$#" -ge 2 ] || die "--deb needs a file"; DEB="$2"; shift 2 ;;
    --rpm) [ "$#" -ge 2 ] || die "--rpm needs a file"; RPM="$2"; shift 2 ;;
    *) die "unknown argument: $1" ;;
  esac
done

for tool in dpkg-deb rpm; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool — not on PATH; nothing was checked"
done

# The one package in $BUNDLE_DIR/<kind>/, or a failure naming what was found.
only_package() {
  local kind="$1" found
  shopt -s nullglob
  found=("$BUNDLE_DIR/$kind/"*."$kind")
  shopt -u nullglob
  case "${#found[@]}" in
    1) printf '%s' "${found[0]}" ;;
    0) die "no .$kind in $BUNDLE_DIR/$kind" ;;
    *) die "${#found[@]} .$kind files in $BUNDLE_DIR/$kind, expected one: ${found[*]}" ;;
  esac
}
[ -n "$DEB" ] || DEB="$(only_package deb)"
[ -n "$RPM" ] || RPM="$(only_package rpm)"
[ -f "$DEB" ] || die "no such .deb: $DEB"
[ -f "$RPM" ] || die "no such .rpm: $RPM"

# Both listings normalised to "perms user group /path", one entry per line.
# dpkg-deb -c: "perms user/group size date time ./path[ -> target]". It prints
# the uid/gid instead when the tar header has no names, as Tauri's deterministic
# headers do, so exactly 0 is mapped to root; any other number stays as printed.
# The path is printed as the tar entry is named: "./usr/…" from dpkg-deb -b,
# but "usr/…" from Tauri's bundler, so either prefix becomes a leading "/".
if ! deb_raw="$(dpkg-deb -c "$DEB")"; then die "dpkg-deb -c failed on $DEB"; fi
DEB_LIST=""
while read -r perms owner _size _date _time path; do
  [ -n "${perms:-}" ] || continue
  path="${path%% -> *}"
  path="${path#./}"
  path="/${path#/}"
  user="${owner%%/*}" group="${owner#*/}"
  [ "$user" != 0 ] || user=root
  [ "$group" != 0 ] || group=root
  DEB_LIST+="$perms $user $group $path"$'\n'
done <<<"$deb_raw"

# rpm -qlp lists names only; the query format adds mode and owner to each.
FORMAT='[%{FILEMODES:perms} %{FILEUSERNAME} %{FILEGROUPNAME} %{FILENAMES}\n]'
if ! RPM_LIST="$(rpm -qp --queryformat "$FORMAT" "$RPM")"; then die "rpm -qp failed on $RPM"; fi

FAILED=0
fail() { printf '\033[1;31m✖ %s\033[0m\n' "$1" >&2; FAILED=1; }

# Asserts on one package's entry for <path>, matched on the whole path field.
# <want> is "helper" (exactly -rwxr-xr-x root root) or "file" (a regular file
# owned by root that neither group nor others can write).
check() {
  local label="$1" list="$2" path="$3" want="$4" perms user group name entry=""
  while read -r perms user group name; do
    if [ "${name:-}" = "$path" ]; then entry="$perms $user $group"; break; fi
  done <<<"$list"
  if [ -z "$entry" ]; then
    fail "$label: $path is missing"
    return
  fi
  read -r perms user group <<<"$entry"
  if [ "$want" = helper ]; then
    [ "$perms $user $group" = "-rwxr-xr-x root root" ] ||
      fail "$label: $path is $perms $user:$group, expected -rwxr-xr-x root:root"
  elif [ "${perms:0:1}" != "-" ] || [ "$user" != root ] ||
    [ "${perms:5:1}" = w ] || [ "${perms:8:1}" = w ]; then
    fail "$label: $path is $perms $user:$group, expected a root-owned file no one else can write"
  fi
}

for pkg in deb rpm; do
  if [ "$pkg" = deb ]; then label="$DEB"; list="$DEB_LIST"; else label="$RPM"; list="$RPM_LIST"; fi
  if [ -z "${list//[[:space:]]/}" ]; then
    fail "$label: the listing is empty"
    continue
  fi
  check "$label" "$list" "$HELPER" helper
  check "$label" "$list" "$POLICY" file
  check "$label" "$list" "$TMPFILES" file
done

[ "$FAILED" = 0 ] || exit 1
printf '\033[1;32m✔ bundle check passed\033[0m (%s, %s)\n' "${DEB##*/}" "${RPM##*/}"
