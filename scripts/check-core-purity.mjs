// leteo-core is the pure domain: synchronous, no I/O. Nothing in the compiler
// stops an import or a dependency, so this check holds the line instead, in
// two halves:
//
// - Source. Every .rs file under src/, tests/, benches/ and examples/, plus
//   build.rs, with comments and string/char literal contents blanked first —
//   so prose may say "no async fn" and a "//" inside a string hides nothing.
//   Patterns match the whole file, not one line at a time, so an import split
//   over several lines is still one import.
// - Dependencies. Every dependency the crate's Cargo.toml declares outside
//   [dev-dependencies] must be on ALLOWED_DEPENDENCIES, by name and by
//   `package`, from the registry (no `path` or `git`). Test-only crates stay
//   free; anything the library links does not.
//
// Usage: node scripts/check-core-purity.mjs [crate-dir]   (default crates/leteo-core)
// Exits 1 with a path:line listing on any violation, or if the crate is absent.
//
// Node built-ins only, like check-versions.mjs; Cargo.toml is read textually.
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';

const ALLOWED_DEPENDENCIES = new Set(['serde']);

// std modules that reach the outside world, and the async machinery.
const IO_MODULES = 'fs|io|net|process|os|env';
const ASYNC_MODULES = 'future|task';
const STD_MODULES = `${IO_MODULES}|${ASYNC_MODULES}`;

const SOURCE_RULES = [
  [new RegExp(`\\b(?:std|core)\\s*::\\s*(?:${STD_MODULES})\\b`, 'g'), 'std I/O or async module'],
  // `use std::{fs, io::Read}` and nested groups: any module name in the braces.
  [
    new RegExp(`\\b(?:std|core)\\s*::\\s*\\{[^;]*?\\b(?:${STD_MODULES})\\b`, 'g'),
    'std I/O or async module in a grouped import',
  ],
  [/\bstd\s*::\s*\*/g, 'glob import of std'],
  [/\bstd\s*::\s*\{[^;]*?[{,]\s*\*/g, 'glob import of std'],
  [/\bstd\s+as\b/g, 'renamed std'],
  [/\bstd\s*::\s*\{[^;]*?\bself\s+as\b/g, 'renamed std'],
  // Reserved keywords since edition 2018, so neither can be an identifier.
  [/\basync\b/g, 'async'],
  [/\bawait\b/g, 'await'],
  [/\b(?:Into)?Future\b/g, 'Future'],
  [/\b(?:tokio|async_trait)\b/g, 'async runtime'],
  [/\b(?:e?print(?:ln)?|dbg)\s*!/g, 'stdout/stderr output'],
  [/\bextern\b/g, 'extern crate or FFI block'],
  // Both pull in source from outside the scanned tree.
  [/#\s*!?\s*\[\s*path\s*=/g, '#[path] module'],
  [/\binclude\s*!/g, 'include!'],
];

// Blanks comments and the contents of string and char literals, keeping every
// newline so offsets still map to the original line numbers.
function stripRust(text) {
  const src = Array.from(text);
  const out = [];
  const keepNewlines = (from, to) => {
    for (let k = from; k < to; k++) out.push(src[k] === '\n' ? '\n' : ' ');
  };
  const isIdent = (c) => c !== undefined && /[\p{L}\p{N}_]/u.test(c);
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    const next = src[i + 1];
    if (c === '/' && next === '/') {
      let j = i;
      while (j < src.length && src[j] !== '\n') j++;
      keepNewlines(i, j);
      i = j;
    } else if (c === '/' && next === '*') {
      let depth = 1;
      let j = i + 2;
      while (j < src.length && depth > 0) {
        if (src[j] === '/' && src[j + 1] === '*') {
          depth++;
          j += 2;
        } else if (src[j] === '*' && src[j + 1] === '/') {
          depth--;
          j += 2;
        } else j++;
      }
      keepNewlines(i, j);
      i = j;
    } else if (c === 'r' && !isIdent(src[i - 1]) && (next === '"' || next === '#')) {
      // Raw string r"…", r#"…"#; a b/c prefix was already copied as an ident char.
      let j = i + 1;
      let hashes = 0;
      while (src[j] === '#') {
        hashes++;
        j++;
      }
      if (src[j] !== '"') {
        out.push(c);
        i++;
        continue;
      }
      const close = `"${'#'.repeat(hashes)}`;
      let k = j + 1;
      while (k < src.length && src.slice(k, k + close.length).join('') !== close) k++;
      out.push('r', '"');
      keepNewlines(j + 1, k);
      out.push('"');
      i = k + close.length;
    } else if (c === '"') {
      let j = i + 1;
      while (j < src.length && src[j] !== '"') j += src[j] === '\\' ? 2 : 1;
      out.push('"');
      keepNewlines(i + 1, j);
      out.push('"');
      i = j + 1;
    } else if (c === "'" && (next === '\\' || src[i + 2] === "'")) {
      // A char literal; otherwise `'` starts a lifetime or label and is kept.
      let j = i + 1;
      while (j < src.length && src[j] !== "'") j += src[j] === '\\' ? 2 : 1;
      out.push("'", ' ', "'");
      i = j + 1;
    } else {
      out.push(c);
      i++;
    }
  }
  return out.join('');
}

function rustFiles(dir) {
  const files = [];
  const walk = (path) => {
    for (const entry of readdirSync(path, { withFileTypes: true })) {
      const child = join(path, entry.name);
      if (entry.isDirectory()) walk(child);
      else if (entry.isFile() && entry.name.endsWith('.rs')) files.push(child);
    }
  };
  for (const sub of ['src', 'tests', 'benches', 'examples']) {
    if (existsSync(join(dir, sub))) walk(join(dir, sub));
  }
  if (existsSync(join(dir, 'build.rs'))) files.push(join(dir, 'build.rs'));
  return files;
}

const lineOf = (text, index) => text.slice(0, index).split('\n').length;

function checkSource(file, report) {
  const original = readFileSync(file, 'utf8');
  const code = stripRust(original);
  const lines = original.split('\n');
  for (const [pattern, label] of SOURCE_RULES) {
    for (const match of code.matchAll(pattern)) {
      const line = lineOf(code, match.index);
      report(file, line, `${label}: ${lines[line - 1].trim()}`);
    }
  }
}

// Drops a TOML `#` comment, leaving any `#` inside a quoted string alone.
function stripTomlComment(line) {
  let quote = null;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (quote) {
      if (c === '\\' && quote === '"') i++;
      else if (c === quote) quote = null;
    } else if (c === '"' || c === "'") quote = c;
    else if (c === '#') return line.slice(0, i);
  }
  return line;
}

// Splits a dotted TOML key or header into its segments, unquoting each.
function keySegments(text) {
  const segments = [];
  const pattern = /\s*("(?:[^"\\]|\\.)*"|'[^']*'|[A-Za-z0-9_-]+)\s*(\.|$)/y;
  let match = pattern.exec(text);
  while (match) {
    segments.push(match[1].replace(/^["']|["']$/g, ''));
    if (match[2] !== '.') return segments;
    match = pattern.exec(text);
  }
  return null;
}

const isRestrictedTable = (name) => name === 'dependencies' || /^build[-_]dependencies$/.test(name);

// What a table header means for the allowlist: a table of dependencies, the
// table of a single named dependency, or neither.
function classifyHeader(segments) {
  const rest = segments[0] === 'target' && segments.length >= 3 ? segments.slice(2) : segments;
  if (segments[0] === 'target' && segments.length < 3) return { kind: 'other' };
  if (!isRestrictedTable(rest[0])) return { kind: 'other' };
  if (rest.length === 1) return { kind: 'table' };
  if (rest.length === 2) return { kind: 'dependency', name: rest[1] };
  return { kind: 'other' };
}

function checkManifest(file, report) {
  const lines = readFileSync(file, 'utf8').split('\n');
  let context = { kind: 'other' };
  lines.forEach((raw, index) => {
    const line = stripTomlComment(raw).trim();
    const lineNo = index + 1;
    if (line === '') return;
    const header = line.match(/^\[([^[\]]+)\]$/);
    if (header || line.startsWith('[[')) {
      context = header ? classifyHeader(keySegments(header[1]) ?? []) : { kind: 'other' };
      if (context.kind === 'dependency' && !ALLOWED_DEPENDENCIES.has(context.name)) {
        report(file, lineNo, `dependency not on the allowlist: ${context.name}`);
      }
      return;
    }
    if (context.kind === 'other') return;
    if (context.kind === 'table') {
      const key = line.match(
        /^((?:"(?:[^"\\]|\\.)*"|'[^']*'|[A-Za-z0-9_-]+)(?:\s*\.\s*(?:"(?:[^"\\]|\\.)*"|'[^']*'|[A-Za-z0-9_-]+))*)\s*=/,
      );
      const name = key && keySegments(key[1])?.[0];
      if (name && !ALLOWED_DEPENDENCIES.has(name)) {
        report(file, lineNo, `dependency not on the allowlist: ${name}`);
      }
    }
    // Wherever it appears in a dependency's entry, `package` names the crate
    // actually linked, and `path`/`git` swap in a source nobody reviewed.
    for (const match of line.matchAll(/\bpackage\s*=\s*["']([^"']*)["']/g)) {
      if (!ALLOWED_DEPENDENCIES.has(match[1])) {
        report(file, lineNo, `dependency not on the allowlist: package ${match[1]}`);
      }
    }
    if (/\b(?:path|git)\s*=/.test(line)) {
      report(file, lineNo, `dependency from a path or git source: ${line}`);
    }
  });
}

const dir = process.argv[2] ?? 'crates/leteo-core';
const manifest = join(dir, 'Cargo.toml');
if (!existsSync(manifest) || !existsSync(join(dir, 'src')) || !statSync(dir).isDirectory()) {
  console.error(`✖ ${dir} is not a crate (no Cargo.toml or src/) — nothing was checked`);
  process.exit(1);
}

const violations = [];
const report = (file, line, message) =>
  violations.push(`${relative(process.cwd(), file)}:${line}: ${message}`);

for (const file of rustFiles(dir)) checkSource(file, report);
checkManifest(manifest, report);

if (violations.length > 0) {
  console.error(`✖ ${dir} must stay free of I/O, async and unlisted dependencies:`);
  for (const violation of violations) console.error(`  ${violation}`);
  process.exit(1);
}
console.log(`✔ ${dir} is pure`);
