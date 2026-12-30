// Probes the leteo-bin AUR recipe, packaging/aur/leteo-bin/PKGBUILD. makepkg
// is not on this host or on CI, so each case sources the PKGBUILD in bash the
// way makepkg does: once to read its fields, and once to run package() against
// a fake data.tar.gz (the deb's payload, which makepkg would have extracted
// into $srcdir) built with GNU tar from a staging tree. Every way the payload
// can be wrong — a missing helper, policy or tmpfiles entry, no data.tar.* or
// more than one — must fail package().
//
// Node built-ins only (node:test), like the other gate probes.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import { after, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const PKGBUILD = join(root, 'packaging', 'aur', 'leteo-bin', 'PKGBUILD');
const scratch = mkdtempSync(join(tmpdir(), 'leteo-aur-'));
after(() => rmSync(scratch, { recursive: true, force: true }));

const HELPER = 'usr/lib/leteo/leteo-helper';
const POLICY = 'usr/share/polkit-1/actions/com.stvcloud.leteo.helper.policy';
const TMPFILES = 'usr/lib/tmpfiles.d/leteo.conf';
const LICENSE = 'usr/share/licenses/leteo-bin/LICENSE';

// Git exports GIT_DIR and friends to its hooks; none of them belong here.
function cleanEnv() {
  return Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_')));
}

const FIELDS = [
  'pkgname',
  'pkgver',
  'pkgrel',
  'pkgdesc',
  'url',
  'arch',
  'license',
  'depends',
  'optdepends',
  'provides',
  'conflicts',
  'options',
  '_debname',
  'source',
  'sha256sums',
];

// Sources the PKGBUILD and prints each field as name, count, then its
// elements, all NUL-terminated; a scalar reads as a one-element array.
function sourcePkgbuild(path = PKGBUILD) {
  const dump = `source "$1" || exit 1; shift
for __v; do
  declare -n __a=$__v
  printf '%s\\0%s\\0' "$__v" "\${#__a[@]}"
  (( \${#__a[@]} )) && printf '%s\\0' "\${__a[@]}"
  unset -n __a
done
`;
  const run = spawnSync('bash', ['-c', dump, '_', path, ...FIELDS], {
    encoding: 'utf8',
    env: cleanEnv(),
  });
  assert.equal(run.status, 0, run.stderr);
  const parts = run.stdout.split('\0');
  const fields = {};
  let i = 0;
  while (i < parts.length - 1) {
    const name = parts[i];
    const count = Number(parts[i + 1]);
    fields[name] = parts.slice(i + 2, i + 2 + count);
    i += 2 + count;
  }
  return fields;
}

// The version and deb hash the committed recipe is at; aur-bump.mjs moves both each release.
const committed = sourcePkgbuild();
const VERSION = committed.pkgver[0];
const DEB_HASH = committed.sha256sums[0];

describe('the PKGBUILD fields', () => {
  const f = sourcePkgbuild();
  const scalar = (name) => {
    assert.equal(f[name].length, 1, `${name} is not a scalar`);
    return f[name][0];
  };

  test('name, version, release, description and url', () => {
    assert.equal(scalar('pkgname'), 'leteo-bin');
    assert.match(scalar('pkgver'), /^\d+\.\d+\.\d+$/);
    assert.equal(scalar('pkgrel'), '1');
    assert.ok(scalar('pkgdesc').trim().length > 0, 'pkgdesc is empty');
    assert.equal(scalar('url'), 'https://github.com/stevenyepes/leteo');
  });

  test('arch, license, dependencies, provides, conflicts and options', () => {
    assert.deepEqual(f.arch, ['x86_64']);
    assert.deepEqual(f.license, ['MIT']);
    assert.deepEqual(f.depends, ['webkit2gtk-4.1', 'gtk3', 'polkit', 'diffutils']);
    assert.equal(f.optdepends.length, 2, f.optdepends.join('\n'));
    assert.ok(f.optdepends[0].startsWith('pacman-contrib:'), f.optdepends[0]);
    assert.ok(f.optdepends[1].startsWith('snapper:'), f.optdepends[1]);
    assert.deepEqual(f.provides, ['leteo']);
    assert.deepEqual(f.conflicts, ['leteo']);
    assert.deepEqual(f.options, ['!strip', '!debug']);
  });

  test('the deb and the licence pinned to the tag are the sources', () => {
    assert.equal(scalar('_debname'), `Leteo_${VERSION}_amd64.deb`);
    assert.deepEqual(f.source, [
      `leteo-${VERSION}.deb::https://github.com/stevenyepes/leteo/releases/download/v${VERSION}/Leteo_${VERSION}_amd64.deb`,
      `LICENSE-${VERSION}::https://raw.githubusercontent.com/stevenyepes/leteo/v${VERSION}/LICENSE`,
    ]);
  });

  test('every source has a sha256 and none is SKIP or a placeholder', () => {
    assert.equal(f.sha256sums.length, f.source.length);
    for (const sum of f.sha256sums) {
      assert.match(sum, /^[0-9a-f]{64}$/);
      assert.doesNotMatch(sum, /^0+$/);
    }
  });

  // aur-bump.mjs edits these lines with anchored regexes, so each must appear
  // exactly once, in this shape.
  test('the lines the bump script rewrites appear once each', () => {
    const text = readFileSync(PKGBUILD, 'utf8');
    for (const anchor of [
      /^pkgver=.*$/gm,
      /^pkgrel=.*$/gm,
      /^_debname=".*\$\{pkgver\}.*"$/gm,
      /^sha256sums=\('[0-9a-f]{64}' '[0-9a-f]{64}'\)$/gm,
    ]) {
      assert.equal(text.match(anchor)?.length, 1, String(anchor));
    }
    assert.doesNotMatch(text, /SKIP/);
  });
});

// aur-bump.mjs writes the committed .SRCINFO with `makepkg --printsrcinfo`. CI has no
// makepkg to regenerate it, so this checks that it says what the PKGBUILD says.
test('.SRCINFO carries the PKGBUILD fields in makepkg layout', () => {
  const lines = readFileSync(join(dirname(PKGBUILD), '.SRCINFO'), 'utf8').split('\n');
  assert.equal(lines[0], 'pkgbase = leteo-bin');
  assert.deepEqual(lines.slice(-3), ['', 'pkgname = leteo-bin', '']);
  const values = {};
  for (const line of lines.slice(1, -3)) {
    const m = line.match(/^\t(\w+) = (.*)$/);
    assert.ok(m, `not a tab-indented key = value line: ${JSON.stringify(line)}`);
    values[m[1]] ??= [];
    values[m[1]].push(m[2]);
  }
  const f = sourcePkgbuild();
  const keys = [
    'pkgdesc',
    'pkgver',
    'pkgrel',
    'url',
    'arch',
    'license',
    'depends',
    'optdepends',
    'provides',
    'conflicts',
    'options',
    'source',
    'sha256sums',
  ];
  assert.deepEqual(Object.keys(values), keys);
  for (const key of keys) assert.deepEqual(values[key], f[key], key);
});

let cases = 0;
// A scratch srcdir holding LICENSE-<pkgver> and the data.tar.* archives named in
// `archives`, each packed from a staging tree of the payload files (`omit`
// drops one), plus an empty pkgdir.
function payload({ omit, helperMode = 0o755, archives = ['data.tar.gz'] } = {}) {
  const dir = join(scratch, String(cases++));
  const stage = join(dir, 'stage');
  const src = join(dir, 'src');
  const pkg = join(dir, 'pkg');
  for (const sub of [stage, src, pkg]) mkdirSync(sub, { recursive: true });
  const files = {
    'usr/bin/leteo': '#!/bin/sh\n',
    [HELPER]: '#!/bin/sh\n',
    [POLICY]: '<policyconfig/>\n',
    [TMPFILES]: 'd /var/lib/leteo 0755 root root -\n',
  };
  for (const [path, body] of Object.entries(files)) {
    if (path === omit) continue;
    mkdirSync(dirname(join(stage, path)), { recursive: true });
    writeFileSync(join(stage, path), body);
  }
  if (omit !== HELPER) chmodSync(join(stage, HELPER), helperMode);
  if (archives.length > 0) {
    const tar = spawnSync('tar', ['-czf', join(src, archives[0]), '-C', stage, '.'], {
      encoding: 'utf8',
    });
    assert.equal(tar.status, 0, tar.stderr);
    // package() rejects a second archive before reading either.
    for (const name of archives.slice(1)) copyFileSync(join(src, archives[0]), join(src, name));
  }
  writeFileSync(join(src, `LICENSE-${VERSION}`), 'MIT License\n');
  return { src, pkg };
}

function runPackage(options) {
  const { src, pkg } = payload(options);
  const run = spawnSync(
    'bash',
    ['-c', 'source "$1"; srcdir=$2; pkgdir=$3; package', '_', PKGBUILD, src, pkg],
    { encoding: 'utf8', env: cleanEnv() },
  );
  return { status: run.status, out: run.stdout + run.stderr, pkg };
}

describe('package()', () => {
  test('installs the helper 0755, the policy, the tmpfiles entry and the licence', () => {
    const run = runPackage();
    assert.equal(run.status, 0, run.out);
    for (const path of [HELPER, POLICY, TMPFILES, LICENSE]) {
      assert.ok(existsSync(join(run.pkg, path)), `missing /${path}`);
    }
    assert.equal(statSync(join(run.pkg, HELPER)).mode & 0o7777, 0o755);
    assert.equal(readFileSync(join(run.pkg, LICENSE), 'utf8'), 'MIT License\n');
  });

  test('sets the helper to 0755 when the deb carries it 0700', () => {
    const run = runPackage({ helperMode: 0o700 });
    assert.equal(run.status, 0, run.out);
    assert.equal(statSync(join(run.pkg, HELPER)).mode & 0o7777, 0o755);
  });

  for (const [what, omit] of [
    ['helper', HELPER],
    ['policy', POLICY],
    ['tmpfiles entry', TMPFILES],
  ]) {
    test(`fails when the deb lacks the ${what}, and names it`, () => {
      const run = runPackage({ omit });
      assert.notEqual(run.status, 0, run.out);
      assert.ok(run.out.includes(`/${omit}`), run.out);
    });
  }

  test('fails when there is no data.tar.*', () => {
    const run = runPackage({ archives: [] });
    assert.notEqual(run.status, 0, run.out);
  });

  test('fails when there are two data.tar.* files', () => {
    const run = runPackage({ archives: ['data.tar.gz', 'data.tar.xz'] });
    assert.notEqual(run.status, 0, run.out);
  });
});

// package() checks the files tauri.conf.json tells the bundler to put in the
// deb; a path added to or renamed in one must be changed in the other.
test('package() checks exactly the files tauri.conf.json adds to the deb', () => {
  const conf = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
  const expected = Object.keys(conf.bundle.linux.deb.files).sort();
  const text = readFileSync(PKGBUILD, 'utf8');
  const loop = text.match(/^\s*for f in ([^;]*); do$/m);
  assert.ok(loop, 'no `for f in …; do` loop in package()');
  const checked = loop[1]
    .split(/[\s\\]+/)
    .filter(Boolean)
    .map((p) => `/${p}`)
    .sort();
  assert.deepEqual(checked, expected);
});

// scripts/aur-bump.mjs, run on a scratch copy of the PKGBUILD and .SRCINFO with
// the committed fixture SHA256SUMS and a stub makepkg. The stub logs where and
// how it was called, refuses anything but --printsrcinfo, and prints a canned
// .SRCINFO, using only shell builtins. Every failure must leave both files as
// they were, byte for byte.
const BUMP = join(root, 'scripts', 'aur-bump.mjs');
const FIXTURE = join(root, 'scripts', 'fixtures', 'aur-bump', 'SHA256SUMS');
const FIXTURE_TEXT = readFileSync(FIXTURE, 'utf8');
const FIXTURE_DEB = FIXTURE_TEXT.match(/^([0-9a-f]{64}) {2}Leteo_0\.2\.0_amd64\.deb$/m)[1];
const CANNED = 'pkgbase = leteo-bin\n\tpkgver = 0.2.0\n\npkgname = leteo-bin\n';
const MAKEPKG_STUB = `#!/bin/sh
printf '%s\\n%s\\n' "$PWD" "$*" >> "$MAKEPKG_LOG"
[ "$*" = --printsrcinfo ] || exit 2
printf '%s' '${CANNED}'
`;

// A scratch --dir holding copies of the real PKGBUILD and .SRCINFO, and a bin/
// with `makepkg` as the stub (null: none, and PATH is only bin/). `sums` is
// the SHA256SUMS text to use instead of the fixture.
function bumpCase({ sums, makepkg = MAKEPKG_STUB } = {}) {
  const dir = join(scratch, `bump-${cases++}`);
  const pkg = join(dir, 'leteo-bin');
  const bin = join(dir, 'bin');
  for (const sub of [pkg, bin]) mkdirSync(sub, { recursive: true });
  for (const name of ['PKGBUILD', '.SRCINFO']) {
    copyFileSync(join(dirname(PKGBUILD), name), join(pkg, name));
  }
  if (makepkg !== null) writeFileSync(join(bin, 'makepkg'), makepkg, { mode: 0o755 });
  const sumsPath = sums === undefined ? FIXTURE : join(dir, 'SHA256SUMS');
  if (sums !== undefined) writeFileSync(sumsPath, sums);
  const log = join(dir, 'makepkg.log');
  const env = {
    ...cleanEnv(),
    PATH: makepkg === null ? bin : `${bin}${delimiter}${process.env.PATH}`,
    MAKEPKG_LOG: log,
  };
  const files = () => ({
    PKGBUILD: readFileSync(join(pkg, 'PKGBUILD')),
    SRCINFO: readFileSync(join(pkg, '.SRCINFO')),
  });
  const before = files();
  const bump = (version) => {
    const run = spawnSync(process.execPath, [BUMP, version, '--sums', sumsPath, '--dir', pkg], {
      encoding: 'utf8',
      env,
    });
    return { status: run.status, stdout: run.stdout, stderr: run.stderr };
  };
  return { pkg, log, before, files, bump };
}

describe('aur-bump.mjs', () => {
  test('imports only node: built-ins and never runs git or ssh', () => {
    const text = readFileSync(BUMP, 'utf8');
    const imports = [...text.matchAll(/^import .* from '([^']*)';$/gm)].map((m) => m[1]);
    assert.ok(imports.length > 0);
    for (const spec of imports) assert.match(spec, /^node:/);
    assert.doesNotMatch(text, /['"`](git|ssh)\b/);
  });

  test('bumps to the fixture release and regenerates .SRCINFO with makepkg', () => {
    const c = bumpCase();
    const run = c.bump('0.2.0');
    assert.equal(run.status, 0, run.stderr);
    const f = sourcePkgbuild(join(c.pkg, 'PKGBUILD'));
    assert.deepEqual(f.pkgver, ['0.2.0']);
    assert.deepEqual(f.pkgrel, ['1']);
    assert.deepEqual(f._debname, ['Leteo_0.2.0_amd64.deb']);
    const license = createHash('sha256')
      .update(readFileSync(join(root, 'LICENSE')))
      .digest('hex');
    assert.deepEqual(f.sha256sums, [FIXTURE_DEB, license]);
    assert.deepEqual(readFileSync(c.log, 'utf8').split('\n'), [
      realpathSync(c.pkg),
      '--printsrcinfo',
      '',
    ]);
    assert.equal(readFileSync(join(c.pkg, '.SRCINFO'), 'utf8'), CANNED);
    assert.ok(
      run.stdout.includes(
        `✔ leteo-bin ${VERSION}→0.2.0: Leteo_0.2.0_amd64.deb ${DEB_HASH}→${FIXTURE_DEB}`,
      ),
      run.stdout,
    );

    const after = c.files();
    const again = c.bump('0.2.0');
    assert.equal(again.status, 0, again.stderr);
    assert.deepEqual(c.files(), after);
  });

  const debLine = (name) => `${'d'.repeat(64)}  ${name}\n`;
  const withoutDeb = FIXTURE_TEXT.replace(/^.*\.deb\n/m, '');
  for (const [what, version, options, pattern] of [
    ['(a) a version with a release suffix', '0.1.0-3', {}],
    ['(b) a version with a v prefix', 'v0.1.0', {}],
    ['(c) no .deb line', '0.2.0', { sums: withoutDeb }],
    ['(d) two .deb lines', '0.2.0', { sums: FIXTURE_TEXT + debLine('Leteo_0.2.0_arm64.deb') }],
    ['(e) a 63-hex hash', '0.2.0', { sums: FIXTURE_TEXT.replace('0f0f', '0f0') }],
    ['(e) a non-hex hash', '0.2.0', { sums: FIXTURE_TEXT.replace('0f0f', '0g0f') }],
    ['(e) a line with no file name', '0.2.0', { sums: `${FIXTURE_TEXT}${'e'.repeat(64)}\n` }],
    [
      '(f) a deb name _debname does not give',
      '0.2.0',
      { sums: withoutDeb + debLine('leteo_0.2.0_amd64.deb') },
      '_debname',
    ],
    ['(g) no makepkg on PATH', '0.2.0', { makepkg: null }, 'makepkg'],
    ['(h) makepkg failing', '0.2.0', { makepkg: '#!/bin/sh\nexit 1\n' }, 'makepkg'],
  ]) {
    test(`fails and changes nothing on ${what}`, () => {
      const c = bumpCase(options);
      const run = c.bump(version);
      assert.notEqual(run.status, 0, run.stdout);
      assert.match(run.stderr, /✖/);
      if (pattern) assert.ok(run.stderr.includes(pattern), run.stderr);
      assert.doesNotMatch(run.stdout, /✔/);
      assert.deepEqual(c.files(), c.before);
    });
  }
});
