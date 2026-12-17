// The product version is written in three places, one per toolchain, and each
// one ships: npm reads package.json, Cargo stamps the crates from the root
// [workspace.package], and Tauri both names the bundle from tauri.conf.json and
// resolves app.package_info().version (which get_app_info reports) from it.
// Nothing makes them agree except this check, so a release that bumps one and
// forgets another fails here rather than shipping a build whose header, package
// and installer disagree. Every first-party entry in Cargo.lock, a
// `[[package]]` with no `source` line, is checked too: a bump that misses one
// leaves it stale, and `cargo build --locked` then refuses the release, as it
// did for v0.2.0 when leteo-helper and leteo-bench were left at 0.1.0.
//
// Node built-ins only, so it runs before `npm ci` and in either CI job.
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const read = (path) => readFileSync(join(root, path), 'utf8');

// The value of `key` inside the TOML table whose header is exactly `[table]`.
// A line scan is enough for the flat tables read here; no TOML dependency.
function tomlValue(text, table, key) {
  let inTable = false;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (line.startsWith('[')) {
      inTable = line === `[${table}]`;
      continue;
    }
    const match = inTable && line.match(new RegExp(`^${key}\\s*=\\s*"([^"]*)"`));
    if (match) return match[1];
  }
  return undefined;
}

// Cargo.lock is a list of `[[package]]` blocks; the workspace's own crates are
// the ones with no `source`, since they come from a path, not a registry.
function firstParty(text) {
  return text
    .split('[[package]]')
    .slice(1)
    .filter((block) => !/^source = /m.test(block))
    .map((block) => [
      block.match(/^name = "([^"]*)"/m)?.[1],
      block.match(/^version = "([^"]*)"/m)?.[1],
    ]);
}

const lock = read('Cargo.lock');
const versions = [
  ['package.json .version', JSON.parse(read('package.json')).version],
  [
    'Cargo.toml [workspace.package] version',
    tomlValue(read('Cargo.toml'), 'workspace.package', 'version'),
  ],
  ['src-tauri/tauri.conf.json .version', JSON.parse(read('src-tauri/tauri.conf.json')).version],
  ...firstParty(lock).map(([name, version]) => [`Cargo.lock ${name}`, version]),
];
if (!versions.some(([label]) => label === 'Cargo.lock leteo-core')) {
  versions.push(['Cargo.lock leteo-core', undefined]);
}

const width = Math.max(...versions.map(([label]) => label.length));
for (const [label, version] of versions) {
  console.log(`${label.padEnd(width)}  ${version ?? '(missing)'}`);
}

const distinct = new Set(versions.map(([, version]) => version));
if (distinct.size !== 1 || distinct.has(undefined)) {
  console.error('\n✖ versions disagree — set every field above to the same value');
  process.exit(1);
}
console.log(`\n✔ versions agree: ${versions[0][1]}`);
