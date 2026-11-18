// Probes scripts/check-bundle.sh. The script itself only runs in build.yml, on
// packages the bundler really built; nothing on a PR does. So each case here
// runs it against fake packages whose content is the listing that stub
// `dpkg-deb` and `rpm` print back, in the real tools' formats, and checks that
// every way a package can be wrong (a missing file, a writable or non-root
// helper, a glob that matches nothing or too much, a missing tool) fails it.
//
// Node built-ins only (node:test), like the other gate probes; neither dpkg-deb
// nor rpm need be installed.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import { after, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const script = join(root, 'scripts', 'check-bundle.sh');
const scratch = mkdtempSync(join(tmpdir(), 'leteo-bundle-'));
after(() => rmSync(scratch, { recursive: true, force: true }));

const HELPER = '/usr/lib/leteo/leteo-helper';
const POLICY = '/usr/share/polkit-1/actions/com.stvcloud.leteo.helper.policy';
const TMPFILES = '/usr/lib/tmpfiles.d/leteo.conf';

// The fake package file is the listing: each stub checks it was asked the
// query the script relies on and prints the file back, using only shell
// builtins so it still runs on the bare PATH of the missing-tool cases.
const ECHO_LAST =
  'for f; do :; done\nwhile IFS= read -r l; do printf \'%s\\n\' "$l"; done < "$f"\n';
const DPKG_DEB_STUB = `#!/bin/sh\n[ "$1" = -c ] || exit 2\n${ECHO_LAST}`;
const RPM_STUB = `#!/bin/sh\ncase "$*" in -qp\\ --queryformat\\ *) ;; *) exit 2 ;; esac\n${ECHO_LAST}`;

// A correct package's entries; a case overrides one by path, or drops it (null).
const ENTRIES = [
  { path: '/usr', perms: 'drwxr-xr-x', user: 'root', group: 'root' },
  { path: '/usr/bin/leteo', perms: '-rwxr-xr-x', user: 'root', group: 'root' },
  { path: HELPER, perms: '-rwxr-xr-x', user: 'root', group: 'root' },
  { path: POLICY, perms: '-rw-r--r--', user: 'root', group: 'root' },
  { path: TMPFILES, perms: '-rw-r--r--', user: 'root', group: 'root' },
];

function entries(overrides = {}) {
  const list = ENTRIES.flatMap((e) => {
    if (!(e.path in overrides)) return [e];
    return overrides[e.path] === null ? [] : [{ ...e, ...overrides[e.path] }];
  });
  return list.concat(overrides.extra ?? []);
}

// `dpkg-deb -c`: perms owner/group size date time ./path. Tauri's bundler names
// its tar entries without the "./" (usr/…); `prefix: ''` lists them that way.
const debListing = ({ prefix = '.', ...overrides }) =>
  entries(overrides)
    .map(
      (e) =>
        `${e.perms} ${e.user}/${e.group} ${'1234'.padStart(8)} 2026-01-01 00:00 ${prefix}${prefix ? e.path : e.path.slice(1)}\n`,
    )
    .join('');
// `rpm -qp --queryformat '[%{FILEMODES:perms} %{FILEUSERNAME} %{FILEGROUPNAME} %{FILENAMES}\n]'`
const rpmListing = (overrides) =>
  entries(overrides)
    .map((e) => `${e.perms} ${e.user} ${e.group} ${e.path}\n`)
    .join('');

const which = (tool) => {
  const run = spawnSync('sh', ['-c', `command -v ${tool}`], { encoding: 'utf8' });
  assert.equal(run.status, 0, `${tool} not found on the host`);
  return run.stdout.trim();
};

let cases = 0;
// A scratch bundle dir with `debs` .deb and `rpms` .rpm files, and a bin/ of
// stubs. `tools` names the stubs to write; `bare` gives a PATH of only bin/,
// with the few host tools the script needs linked in.
function bundle({ deb = {}, rpm = {}, debs = 1, rpms = 1, tools = ['dpkg-deb', 'rpm'], bare }) {
  const dir = join(scratch, String(cases++));
  const bin = join(dir, 'bin');
  for (const sub of ['bundle/deb', 'bundle/rpm', 'bin'])
    mkdirSync(join(dir, sub), { recursive: true });
  for (let i = 0; i < debs; i++) {
    writeFileSync(join(dir, 'bundle/deb', `leteo_0.1.0-${i}_amd64.deb`), debListing(deb));
  }
  for (let i = 0; i < rpms; i++) {
    writeFileSync(join(dir, 'bundle/rpm', `leteo-0.1.0-${i}.x86_64.rpm`), rpmListing(rpm));
  }
  const stubs = { 'dpkg-deb': DPKG_DEB_STUB, rpm: RPM_STUB };
  for (const tool of tools) writeFileSync(join(bin, tool), stubs[tool], { mode: 0o755 });
  if (bare) for (const tool of ['bash', 'dirname']) symlinkSync(which(tool), join(bin, tool));
  return { dir, PATH: bare ? bin : `${bin}${delimiter}${process.env.PATH}` };
}

// Git exports GIT_DIR and friends to its hooks; none of them belong here.
function cleanEnv() {
  return Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_')));
}

function checkBundle(options = {}, args = []) {
  const { dir, PATH } = bundle(options);
  const env = { ...cleanEnv(), PATH, CHECK_BUNDLE_DIR: join(dir, 'bundle') };
  const run = spawnSync(
    script,
    args.map((a) => a.replace('$DIR', dir)),
    { encoding: 'utf8', env },
  );
  return {
    status: run.status,
    stdout: run.stdout,
    stderr: run.stderr,
    out: run.stdout + run.stderr,
  };
}

const fails = (run, pattern) => {
  assert.notEqual(run.status, 0, run.out);
  assert.match(run.stderr, /✖/);
  if (pattern) assert.ok(run.stderr.includes(pattern), run.stderr);
  assert.doesNotMatch(run.stdout, /✔/);
};

test('a correct deb and rpm pass', () => {
  const run = checkBundle();
  assert.equal(run.status, 0, run.out);
  assert.match(run.stdout, /✔/);
});

test('a deb whose entries have no ./ prefix, as Tauri writes them, passes', () => {
  const run = checkBundle({ deb: { prefix: '' } });
  assert.equal(run.status, 0, run.out);
  assert.match(run.stdout, /✔/);
});

test('--deb and --rpm name the packages, so the globs are not consulted', () => {
  const run = checkBundle({ debs: 2, rpms: 2 }, [
    '--deb',
    '$DIR/bundle/deb/leteo_0.1.0-1_amd64.deb',
    '--rpm',
    '$DIR/bundle/rpm/leteo-0.1.0-1.x86_64.rpm',
  ]);
  assert.equal(run.status, 0, run.out);
});

for (const kind of ['deb', 'rpm']) {
  describe(`the ${kind}`, () => {
    for (const path of [HELPER, POLICY, TMPFILES]) {
      test(`fails without ${path}, and names it`, () => {
        fails(checkBundle({ [kind]: { [path]: null } }), path);
      });
    }

    for (const perms of ['-rwxrwxr-x', '-rw-r--r--', 'lrwxrwxrwx']) {
      test(`fails on a helper with mode ${perms}`, () => {
        fails(checkBundle({ [kind]: { [HELPER]: { perms } } }), HELPER);
      });
    }

    const notRoot = kind === 'deb' ? '1000' : 'builder';
    test(`fails on a helper owned by ${notRoot}`, () => {
      fails(checkBundle({ [kind]: { [HELPER]: { user: notRoot, group: notRoot } } }), HELPER);
    });

    test('fails on a helper in a non-root group', () => {
      fails(checkBundle({ [kind]: { [HELPER]: { group: 'users' } } }), HELPER);
    });

    test('fails on a world-writable policy', () => {
      fails(checkBundle({ [kind]: { [POLICY]: { perms: '-rw-r--rw-' } } }), POLICY);
    });

    test('fails on a group-writable tmpfiles entry', () => {
      fails(checkBundle({ [kind]: { [TMPFILES]: { perms: '-rw-rw-r--' } } }), TMPFILES);
    });

    test('fails on a policy not owned by root', () => {
      fails(checkBundle({ [kind]: { [POLICY]: { user: notRoot } } }), POLICY);
    });

    test('is not satisfied by leteo-helper.bak', () => {
      const extra = [{ path: `${HELPER}.bak`, perms: '-rwxr-xr-x', user: 'root', group: 'root' }];
      fails(checkBundle({ [kind]: { [HELPER]: null, extra } }), HELPER);
    });

    test('fails on an empty listing', () => {
      const empty = Object.fromEntries(ENTRIES.map((e) => [e.path, null]));
      fails(checkBundle({ [kind]: empty }));
    });
  });
}

// Tauri writes the deb's tar headers with uid/gid 0 and no names, and
// dpkg-deb -c then prints the numbers: 0/0 is root, nothing else is.
describe('the deb with numeric owners', () => {
  test('passes when every entry is 0/0', () => {
    const numeric = Object.fromEntries(ENTRIES.map((e) => [e.path, { user: '0', group: '0' }]));
    const run = checkBundle({ deb: numeric });
    assert.equal(run.status, 0, run.out);
    assert.match(run.stdout, /✔/);
  });

  for (const [user, group] of [
    ['1000', '1000'],
    ['0', '1000'],
    ['00', '0'],
  ]) {
    test(`fails on a helper owned by ${user}/${group}`, () => {
      fails(checkBundle({ deb: { [HELPER]: { user, group } } }), HELPER);
    });
  }

  test('fails on a policy owned by 1000/0', () => {
    fails(checkBundle({ deb: { [POLICY]: { user: '1000', group: '0' } } }), POLICY);
  });
});

describe('package globs', () => {
  test('no .deb fails', () => fails(checkBundle({ debs: 0 }), '.deb'));
  test('two .deb fail', () => fails(checkBundle({ debs: 2 }), '.deb'));
  test('no .rpm fails', () => fails(checkBundle({ rpms: 0 }), '.rpm'));
  test('two .rpm fail', () => fails(checkBundle({ rpms: 2 }), '.rpm'));
  test('a --deb that does not exist fails', () => {
    fails(checkBundle({}, ['--deb', '$DIR/nope.deb']), 'nope.deb');
  });
});

describe('tools', () => {
  test('rpm missing from PATH fails, and is named', () => {
    fails(checkBundle({ tools: ['dpkg-deb'], bare: true }), 'rpm');
  });

  test('dpkg-deb missing from PATH fails, and is named', () => {
    fails(checkBundle({ tools: ['rpm'], bare: true }), 'dpkg-deb');
  });

  test('the bare PATH alone is enough for a correct pair', () => {
    const run = checkBundle({ bare: true });
    assert.equal(run.status, 0, run.out);
  });
});

// The packaged files have to agree with the constants the app launches and
// names: the helper path, the polkit action and the policy's install path all
// come from gate.rs, so a rename there that misses one of these fails here.
const read = (path) => readFileSync(join(root, path), 'utf8');
const gateRs = read('crates/leteo-core/src/domain/gate.rs');
function gateConst(name) {
  const found = gateRs.match(new RegExp(`^pub const ${name}: &str = "([^"]+)";$`, 'm'));
  assert.ok(found, `pub const ${name}: &str not found in gate.rs`);
  return found[1];
}

describe('agreement with gate.rs', () => {
  const gate = {
    HELPER: gateConst('HELPER'),
    POLKIT_ACTION: gateConst('POLKIT_ACTION'),
    POLKIT_POLICY: gateConst('POLKIT_POLICY'),
  };

  test('the probe checks the paths gate.rs names', () => {
    assert.equal(HELPER, gate.HELPER);
    assert.equal(POLICY, gate.POLKIT_POLICY);
  });

  describe('the polkit policy', () => {
    const policy = read('packaging/polkit/com.stvcloud.leteo.helper.policy');

    test('defines exactly one action, POLKIT_ACTION', () => {
      assert.equal(policy.split('<action ').length - 1, 1, policy);
      assert.ok(policy.includes(`<action id="${gate.POLKIT_ACTION}">`), policy);
    });

    test('pins exec.path to HELPER', () => {
      const exec = `<annotate key="org.freedesktop.policykit.exec.path">${gate.HELPER}</annotate>`;
      assert.ok(policy.includes(exec), policy);
    });

    test('asks an active session for admin auth, kept, and refuses the rest', () => {
      for (const line of [
        '<allow_any>no</allow_any>',
        '<allow_inactive>no</allow_inactive>',
        '<allow_active>auth_admin_keep</allow_active>',
      ]) {
        assert.ok(policy.includes(line), `${line} missing:\n${policy}`);
      }
      assert.doesNotMatch(policy, /allow_gui/);
    });

    // The substring checks above would pass a policy that is not well-formed
    // XML, which polkitd skips; xmllint catches that in CI, on PRs as well as
    // on main and tags.
    for (const workflow of ['build.yml', 'pr-checks.yml']) {
      test(`${workflow} installs xmllint and checks the policy with it`, () => {
        const text = read(`.github/workflows/${workflow}`);
        for (const needle of [
          'libxml2-utils',
          'xmllint --noout --nonet packaging/polkit/com.stvcloud.leteo.helper.policy',
        ]) {
          assert.ok(text.includes(needle), `${workflow} lacks ${needle}`);
        }
      });
    }
  });

  test('the tmpfiles entry only creates /var/log/leteo', () => {
    const lines = read('packaging/tmpfiles/leteo.conf')
      .split('\n')
      .map((l) => l.trim())
      .filter((l) => l !== '' && !l.startsWith('#'));
    assert.deepEqual(lines, ['d /var/log/leteo 0755 root root -']);
  });

  describe('tauri.conf.json', () => {
    const config = JSON.parse(read('src-tauri/tauri.conf.json'));
    const { linux } = config.bundle;
    const FILES = {
      '/usr/lib/leteo/leteo-helper': '../target/release/leteo-helper',
      '/usr/share/polkit-1/actions/com.stvcloud.leteo.helper.policy':
        '../packaging/polkit/com.stvcloud.leteo.helper.policy',
      '/usr/lib/tmpfiles.d/leteo.conf': '../packaging/tmpfiles/leteo.conf',
    };

    for (const kind of ['deb', 'rpm']) {
      test(`the ${kind} installs the helper, the policy and the tmpfiles entry`, () => {
        const files = linux?.[kind]?.files;
        assert.deepEqual(files, FILES);
        for (const path of [gate.HELPER, gate.POLKIT_POLICY, TMPFILES]) {
          assert.ok(Object.hasOwn(files, path), `${kind} files lack ${path}`);
        }
      });
    }

    test('beforeBuildCommand builds the helper, so a bundle never ships a stale one', () => {
      assert.equal(
        config.build.beforeBuildCommand,
        'npm run build && cargo build --release --locked -p leteo-helper',
      );
    });

    test('the AppImage installs no extra files', () => {
      assert.equal(linux?.appimage?.files, undefined);
    });
  });
});
