// Probes scripts/checks.sh itself: "a gate that cannot run fails; it never
// counts as green" (AGENTS.md §7). Each case runs a copy of the script in a
// throwaway repo whose tools are stubs that log their arguments, so what is
// under test is the script's own control flow — which gates it reaches, how it
// treats its arguments and a missing commit range base, what its closing line
// claims — not the gates. The copy's own gate scripts are empty files, and this
// file is not among them, so the probe can never recurse into the real gate.
//
// Node built-ins only (node:test), like the other gate probes.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import { after, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const scratch = mkdtempSync(join(tmpdir(), 'leteo-checks-'));
after(() => rmSync(scratch, { recursive: true, force: true }));

// Logs "<tool> <args>|<RUSTDOCFLAGS>" and succeeds.
const STUB =
  '#!/bin/sh\nprintf \'%s %s|%s\\n\' "$(basename "$0")" "$*" "$RUSTDOCFLAGS" >> "$STUB_LOG"\n';
const GATE_SCRIPTS = [
  'check-ipc-rule.test.mjs',
  'check-core-purity.test.mjs',
  'check-core-purity.mjs',
  'check-versions.mjs',
  'checks.test.mjs',
  'check-bundle.test.mjs',
  'aur-bump.test.mjs',
];

// Git exports GIT_DIR and friends to its hooks; under pre-push they would aim
// every git call here, and the copy's checks.sh, at the real repository.
function cleanEnv() {
  return Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_')));
}

function git(dir, args) {
  const run = spawnSync(
    'git',
    [
      '-c',
      'user.name=probe',
      '-c',
      'user.email=probe@invalid',
      '-c',
      'commit.gpgsign=false',
      ...args,
    ],
    { cwd: dir, encoding: 'utf8', env: cleanEnv() },
  );
  assert.equal(run.status, 0, `git ${args.join(' ')}:\n${run.stderr}`);
}

let copies = 0;
// A fresh repo: the real checks.sh, empty gate scripts, stub tools, one commit
// and no remote — so the default base, origin/main, does not resolve.
function project() {
  const dir = join(scratch, String(copies++));
  mkdirSync(join(dir, 'scripts'), { recursive: true });
  cpSync(join(root, 'scripts', 'checks.sh'), join(dir, 'scripts', 'checks.sh'));
  for (const name of GATE_SCRIPTS) writeFileSync(join(dir, 'scripts', name), '');
  for (const bin of [
    'node_modules/.bin/tsc',
    'node_modules/.bin/biome',
    'node_modules/.bin/vitest',
    'node_modules/.bin/commitlint',
    'stub-bin/cargo',
  ]) {
    mkdirSync(dirname(join(dir, bin)), { recursive: true });
    writeFileSync(join(dir, bin), STUB, { mode: 0o755 });
  }
  git(dir, ['init', '--quiet']);
  git(dir, ['commit', '--quiet', '--allow-empty', '--no-verify', '-m', 'chore: probe']);
  return dir;
}

const ESC = String.fromCharCode(27);
const plain = (text) =>
  text
    .split(ESC)
    .map((part, i) => (i === 0 ? part : part.replace(/^\[[0-9;]*m/, '')))
    .join('');

function checks(args, env = {}) {
  const dir = project();
  const log = join(dir, 'stub.log');
  const base = cleanEnv();
  delete base.CHECKS_BASE;
  delete base.RUSTDOCFLAGS;
  const run = spawnSync('bash', [join(dir, 'scripts', 'checks.sh'), ...args], {
    encoding: 'utf8',
    env: {
      ...base,
      PATH: `${join(dir, 'stub-bin')}${delimiter}${process.env.PATH}`,
      STUB_LOG: log,
      ...env,
    },
  });
  const stdout = plain(run.stdout);
  return {
    status: run.status,
    stdout,
    stderr: plain(run.stderr),
    steps: [...stdout.matchAll(/^==> (.*)$/gm)].map((m) => m[1]),
    closing: stdout.trimEnd().split('\n').at(-1),
    calls: existsSync(log) ? readFileSync(log, 'utf8').trimEnd().split('\n') : [],
  };
}

describe('part arguments', () => {
  for (const args of [
    ['frontend', 'rust'],
    ['rust', 'frontend'],
    ['rust', 'rust'],
  ]) {
    test(`rejects '${args.join(' ')}' before any gate`, () => {
      const run = checks(args);
      assert.equal(run.status, 2, run.stdout + run.stderr);
      assert.match(run.stderr, /only one of 'frontend' or 'rust'/);
      assert.deepEqual(run.steps, []);
      assert.deepEqual(run.calls, []);
    });
  }

  test('still rejects an unknown argument', () => {
    const run = checks(['--nope']);
    assert.equal(run.status, 2);
    assert.deepEqual(run.steps, []);
  });
});

describe('commit range base', () => {
  const failsInPreflight = (run, base) => {
    assert.equal(run.status, 1, run.stdout + run.stderr);
    assert.deepEqual(run.steps, ['Toolchain preflight']);
    assert.ok(!run.calls.some((c) => !c.includes('--version')), run.calls.join('\n'));
    assert.doesNotMatch(run.stdout + run.stderr, /all checks passed/);
    assert.ok(run.stderr.includes(base), run.stderr);
    assert.match(run.stderr, /git fetch origin main/);
    assert.match(run.stderr, /CHECKS_BASE/);
    assert.match(run.stderr, /npm run checks:code/);
  };

  test('a CHECKS_BASE that does not resolve fails before any gate', () => {
    failsInPreflight(
      checks([], { CHECKS_BASE: 'refs/heads/no-such-base' }),
      'refs/heads/no-such-base',
    );
  });

  test('a missing origin/main fails before any gate', () => {
    failsInPreflight(checks([]), 'origin/main');
  });

  test('a base that resolves runs commitlint and ends plainly green', () => {
    const run = checks([], { CHECKS_BASE: 'HEAD' });
    assert.equal(run.status, 0, run.stdout + run.stderr);
    assert.ok(
      run.calls.some((c) => c.startsWith('commitlint --from HEAD --to HEAD')),
      run.calls.join('\n'),
    );
    assert.equal(run.closing, '✔ all checks passed');
  });
});

describe('closing line', () => {
  test('--skip-commitlint needs no base and says commitlint did not run', () => {
    const run = checks(['--skip-commitlint']);
    assert.equal(run.status, 0, run.stdout + run.stderr);
    assert.ok(!run.calls.some((c) => c.startsWith('commitlint')), run.calls.join('\n'));
    assert.equal(run.closing, '✔ all checks passed (commitlint not run)');
  });

  test('frontend names the rust half and commitlint as not run', () => {
    const run = checks(['frontend']);
    assert.equal(run.status, 0, run.stdout + run.stderr);
    assert.ok(!run.calls.some((c) => c.startsWith('cargo') && !c.includes('--version')));
    assert.equal(run.closing, '✔ all checks passed (rust half and commitlint not run)');
  });

  test('rust names the frontend half and commitlint as not run', () => {
    const run = checks(['rust']);
    assert.equal(run.status, 0, run.stdout + run.stderr);
    assert.ok(!run.calls.some((c) => /^(tsc|biome|vitest) /.test(c)));
    assert.equal(run.closing, '✔ all checks passed (frontend half and commitlint not run)');
  });
});

describe('rust half', () => {
  test('runs cargo doc with warnings denied, after cargo test', () => {
    const { status, calls } = checks(['rust']);
    assert.equal(status, 0);
    const testAt = calls.findIndex((c) => c.startsWith('cargo test --workspace'));
    const doc = calls.indexOf('cargo doc --no-deps --workspace|-D warnings');
    assert.ok(testAt >= 0 && doc > testAt, calls.join('\n'));
  });
});
