// Bumps the leteo-bin AUR recipe to a published GitHub Release:
//
//   node scripts/aur-bump.mjs <X.Y.Z> [--sums <file>] [--dir <dir>]
//
// It reads the release's SHA256SUMS (downloaded, or --sums for a local copy),
// rewrites pkgver, pkgrel and sha256sums in packaging/aur/leteo-bin/PKGBUILD
// (or --dir), and regenerates .SRCINFO with `makepkg --printsrcinfo`, so it runs
// on an Arch host. The deb's hash comes only from SHA256SUMS; the licence's is
// the repo's own LICENSE, which makepkg checks against the copy pinned to the tag.
//
// It fails closed: on any error it writes nothing, and it puts the PKGBUILD back
// if makepkg fails after the rewrite. It never runs git or ssh; copying the
// files into the AUR clone and pushing is the maintainer's job (CONTRIBUTING.md).
//
// Node built-ins only, like the other scripts here; tested by aur-bump.test.mjs.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { accessSync, constants, readFileSync, writeFileSync } from 'node:fs';
import { basename, delimiter, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const USAGE = 'usage: aur-bump.mjs <X.Y.Z> [--sums <file>] [--dir <dir>]';
// biome-ignore lint/suspicious/noTemplateCurlyInString: the bash reference _debname is written with
const PKGVER_REF = '${pkgver}';

function fail(reason) {
  console.error(`\n✖ ${reason}`);
  process.exit(1);
}

// The one match of `pattern` (flags gm) in `text`, or a failure naming `what`.
function only(text, pattern, what) {
  const matches = [...text.matchAll(pattern)];
  if (matches.length !== 1) {
    fail(`expected one ${what} line in the PKGBUILD, found ${matches.length}`);
  }
  return matches[0];
}

const args = process.argv.slice(2);
let version;
let sumsPath;
let dir = join(root, 'packaging', 'aur', 'leteo-bin');
while (args.length > 0) {
  const arg = args.shift();
  if (arg === '--sums' || arg === '--dir') {
    const value = args.shift();
    if (value === undefined) fail(`${arg} needs a value`);
    if (arg === '--sums') sumsPath = value;
    else dir = value;
  } else if (version === undefined && !arg.startsWith('--')) {
    version = arg;
  } else {
    fail(`unexpected argument "${arg}" — ${USAGE}`);
  }
}

// 1. The version, as release-version.mjs spells it: no `v`, no suffix.
if (version === undefined) fail(USAGE);
if (!/^\d+\.\d+\.\d+$/.test(version)) fail(`version "${version}" is not X.Y.Z`);

// 2. makepkg, before any input is read: without it .SRCINFO can't be written.
const onPath = (process.env.PATH ?? '').split(delimiter).some((entry) => {
  try {
    accessSync(join(entry || '.', 'makepkg'), constants.X_OK);
    return true;
  } catch {
    return false;
  }
});
if (!onPath) fail('makepkg is not on PATH — run this on an Arch host');

// 3. SHA256SUMS, in `sha256sum` format, with exactly one deb.
let sums;
if (sumsPath !== undefined) {
  try {
    sums = readFileSync(sumsPath, 'utf8');
  } catch (error) {
    fail(`cannot read ${sumsPath}: ${error.message}`);
  }
} else {
  const url = `https://github.com/stevenyepes/leteo/releases/download/v${version}/SHA256SUMS`;
  try {
    const response = await fetch(url);
    if (!response.ok) fail(`${url}: HTTP ${response.status} — is v${version} released?`);
    sums = await response.text();
  } catch (error) {
    fail(`${url}: ${error.message}`);
  }
}
const debs = [];
for (const [index, line] of sums.split('\n').entries()) {
  if (line.trim() === '') continue;
  const match = line.match(/^([0-9a-f]{64}) [ *](\S+)$/);
  if (!match) fail(`SHA256SUMS line ${index + 1} is not "<sha256>  <file>": ${line}`);
  if (match[2].endsWith('.deb')) debs.push({ hash: match[1], name: basename(match[2]) });
}
if (debs.length !== 1) fail(`expected one .deb in SHA256SUMS, found ${debs.length}`);
const [deb] = debs;

// 4. The PKGBUILD lines this script owns, each exactly once.
const pkgbuildPath = join(dir, 'PKGBUILD');
let pkgbuild;
try {
  pkgbuild = readFileSync(pkgbuildPath, 'utf8');
} catch (error) {
  fail(`cannot read ${pkgbuildPath}: ${error.message}`);
}
const oldVersion = only(pkgbuild, /^pkgver=(.*)$/gm, 'pkgver=')[1];
only(pkgbuild, /^pkgrel=.*$/gm, 'pkgrel=');
const debname = only(
  pkgbuild,
  /^_debname="(.*\$\{pkgver\}.*)"$/gm,
  `_debname="…${PKGVER_REF}…"`,
)[1];
const oldHash = only(
  pkgbuild,
  /^sha256sums=\('([0-9a-f]{64})' '[0-9a-f]{64}'\)$/gm,
  "sha256sums=('<deb>' '<licence>')",
)[1];

// 5. The deb the release published must be the one the PKGBUILD downloads.
const expected = debname.replaceAll(PKGVER_REF, version);
if (expected !== deb.name) {
  fail(
    `SHA256SUMS names ${deb.name} but _debname gives ${expected} — fix _debname in the PKGBUILD`,
  );
}

// 6. The licence, as the tag will serve it.
let license;
try {
  license = createHash('sha256')
    .update(readFileSync(join(root, 'LICENSE')))
    .digest('hex');
} catch (error) {
  fail(`cannot hash LICENSE: ${error.message}`);
}

// 7. The rewrite. Replacer functions, so nothing in the values is a pattern.
const bumped = pkgbuild
  .replace(/^pkgver=.*$/m, () => `pkgver=${version}`)
  .replace(/^pkgrel=.*$/m, () => 'pkgrel=1')
  .replace(/^sha256sums=\(.*\)$/m, () => `sha256sums=('${deb.hash}' '${license}')`);
try {
  writeFileSync(pkgbuildPath, bumped);
} catch (error) {
  fail(`cannot write ${pkgbuildPath}: ${error.message}`);
}

// 8–9. .SRCINFO from makepkg; on any failure the PKGBUILD goes back as it was.
function restore(reason) {
  writeFileSync(pkgbuildPath, pkgbuild);
  fail(reason);
}
const srcinfo = spawnSync('makepkg', ['--printsrcinfo'], { cwd: dir, encoding: 'utf8' });
if (srcinfo.error) restore(`makepkg --printsrcinfo: ${srcinfo.error.message}`);
if (srcinfo.status !== 0) {
  const detail = srcinfo.stderr.trimEnd();
  restore(`makepkg --printsrcinfo exited ${srcinfo.status}${detail ? `\n${detail}` : ''}`);
}
if (srcinfo.stdout.trim() === '') restore('makepkg --printsrcinfo printed nothing');
try {
  writeFileSync(join(dir, '.SRCINFO'), srcinfo.stdout);
} catch (error) {
  restore(`cannot write .SRCINFO: ${error.message}`);
}

// 10.
console.log(`✔ leteo-bin ${oldVersion}→${version}: ${deb.name} ${oldHash}→${deb.hash}`);
