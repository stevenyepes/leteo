// Probes biome.jsonc's IPC rule — "invoke() only through the typed wrappers in
// src/lib/" — against a throwaway project holding a copy of the config. Each
// case plants one file and asserts Biome rejects or accepts it. A rule that
// only ever sees the clean tree proves nothing: it passes just as well when its
// globs no longer reach the files they are meant to guard.
//
// Node built-ins only (node:test), like the core-purity probes.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { after, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const biome = join(root, 'node_modules', '.bin', 'biome');
const scratch = mkdtempSync(join(tmpdir(), 'leteo-ipc-rule-'));
after(() => rmSync(scratch, { recursive: true, force: true }));

let copies = 0;
// A fresh project: the real biome.jsonc plus the given files, path → contents.
function project(files) {
  const dir = join(scratch, String(copies++));
  mkdirSync(dir, { recursive: true });
  cpSync(join(root, 'biome.jsonc'), join(dir, 'biome.jsonc'));
  for (const [path, contents] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), contents);
  }
  return dir;
}

function biomeRun(dir, args) {
  return spawnSync(biome, args, { cwd: dir, encoding: 'utf8' });
}

const RAW_INVOKE =
  "import { invoke } from '@tauri-apps/api/core';\n\nexport const f = () => invoke('x');\n";
const ROOT_CORE =
  "import { core } from '@tauri-apps/api';\n\nexport const f = () => core.invoke('x');\n";
const EVENT =
  "import { listen } from '@tauri-apps/api/event';\n\nexport const f = () => listen('x', () => {});\n";
const OPENER =
  "import { openUrl } from '@tauri-apps/plugin-opener';\n\nexport const f = () => openUrl('steam://open/storage');\n";
const OPENER_SUBPATH =
  "import { openUrl } from '@tauri-apps/plugin-opener/probe';\n\nexport const f = () => openUrl('steam://open/storage');\n";

const readSource = (path) => readFileSync(join(root, path), 'utf8');

const rejected = (path, contents) => {
  const run = biomeRun(project({ [path]: contents }), ['lint', path]);
  const output = `${run.stdout}${run.stderr}`;
  assert.notEqual(run.status, 0, `expected Biome to reject ${path}:\n${output}`);
  assert.match(
    output,
    /noRestrictedImports/,
    `expected noRestrictedImports on ${path}:\n${output}`,
  );
};
const accepted = (path, contents) => {
  const run = biomeRun(project({ [path]: contents }), ['lint', path]);
  assert.equal(run.status, 0, `expected Biome to accept ${path}:\n${run.stdout}${run.stderr}`);
};

describe('the IPC rule rejects a raw Tauri import outside src/lib', () => {
  test('in a new top-level folder', () => rejected('src/screens/Probe.ts', RAW_INVOKE));
  test('in a component', () => rejected('src/components/Probe.ts', RAW_INVOKE));
  test('in a hook', () => rejected('src/hooks/useProbe.ts', RAW_INVOKE));
  test('at the src/ root (.ts)', () => rejected('src/nav.ts', RAW_INVOKE));
  test('at the src/ root (.tsx)', () => rejected('src/main.tsx', RAW_INVOKE));
  test('through the package root re-export of core', () =>
    rejected('src/components/Probe2.ts', ROOT_CORE));
  test('through another subpath', () => rejected('src/screens/Events.ts', EVENT));
  test('from the opener plugin in a component', () => rejected('src/components/Opener.ts', OPENER));
  test('from the opener plugin at the src/ root', () => rejected('src/opener.ts', OPENER));
  test('from an opener plugin subpath', () =>
    rejected('src/components/OpenerSub.ts', OPENER_SUBPATH));
});

describe('the IPC rule leaves the transport boundary alone', () => {
  test('src/lib/appInfo.ts', () =>
    accepted('src/lib/appInfo.ts', readSource('src/lib/appInfo.ts')));
  test('a new wrapper under src/lib using the package root', () =>
    accepted('src/lib/events.ts', ROOT_CORE));
  test('src/test/setup.ts', () => accepted('src/test/setup.ts', readSource('src/test/setup.ts')));
  test('a .test.ts file', () => accepted('src/screens/Probe.test.ts', RAW_INVOKE));
  test('a .test.tsx file', () => accepted('src/components/Probe.test.tsx', RAW_INVOKE));
  test('src/lib/steam.ts', () => accepted('src/lib/steam.ts', readSource('src/lib/steam.ts')));
  test('a .test.ts file importing the opener plugin', () =>
    accepted('src/components/Opener.test.ts', OPENER));
});

describe('biome check ignores generated and orchestrator folders', () => {
  for (const folder of ['.release', 'artifacts']) {
    test(`an unparseable file under ${folder}/`, () => {
      const dir = project({
        'src/clean.ts': 'export const clean = 1;\n',
        [`${folder}/broken.json`]: '{ not json',
        [`${folder}/broken.ts`]: 'export const = ;\n',
      });
      const run = biomeRun(dir, ['check', '.']);
      assert.equal(run.status, 0, `expected ${folder}/ to be skipped:\n${run.stdout}${run.stderr}`);
    });
  }
});
