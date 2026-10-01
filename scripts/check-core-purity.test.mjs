// Probes scripts/check-core-purity.mjs against a throwaway copy of leteo-core:
// each case plants one spelling of I/O, async or a dependency in the copy and
// asserts the gate notices. A gate that only ever sees the clean crate proves
// nothing, so this runs in the same checks.sh step as the gate itself.
//
// Node built-ins only (node:test), like the gate.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import {
  appendFileSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { after, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const script = join(root, 'scripts', 'check-core-purity.mjs');
const crate = join(root, 'crates', 'leteo-core');
const scratch = mkdtempSync(join(tmpdir(), 'leteo-purity-'));
after(() => rmSync(scratch, { recursive: true, force: true }));

let copies = 0;
// A fresh copy of the crate (sources and Cargo.toml only, never target/).
function copyCrate() {
  const dir = join(scratch, String(copies++));
  cpSync(join(crate, 'src'), join(dir, 'src'), { recursive: true });
  cpSync(join(crate, 'Cargo.toml'), join(dir, 'Cargo.toml'));
  return dir;
}

function gate(dir) {
  return spawnSync(process.execPath, [script, dir], { encoding: 'utf8' });
}

function withSource(snippet) {
  const dir = copyCrate();
  appendFileSync(join(dir, 'src', 'adapters', 'mod.rs'), `\n${snippet}\n`);
  return dir;
}

function withManifest(edit) {
  const dir = copyCrate();
  const path = join(dir, 'Cargo.toml');
  writeFileSync(path, edit(readFileSync(path, 'utf8')));
  return dir;
}

const passes = (dir) => {
  const run = gate(dir);
  assert.equal(run.status, 0, `expected the gate to pass:\n${run.stdout}${run.stderr}`);
};
const fails = (dir) => {
  const run = gate(dir);
  assert.notEqual(run.status, 0, 'expected the gate to fail, but it exited 0');
  // Every violation is reported as path:line so it can be jumped to.
  assert.match(run.stderr, /\.(rs|toml):\d+:/);
};

describe('check-core-purity', () => {
  test('passes on the real crate', () => passes(crate));

  describe('rejects I/O and async in the source', () => {
    const cases = {
      'grouped import': 'use std::{fs, io::Read};',
      'grouped single import': 'use std::{process::Command};',
      'multi-line grouped import': 'use std::{\n    fs,\n};',
      'nested group': 'use std::{collections::HashMap, net::{TcpStream}};',
      'absolute path': 'pub fn f() { let _ = ::std::fs::read("x"); }',
      'spaced path': 'use std :: io;',
      'std::os': 'use std::os::unix::fs::MetadataExt;',
      'std::env': 'pub fn f() -> bool { std::env::var("X").is_ok() }',
      'glob import of std': 'use std::*;',
      'renamed std': 'use std as s;',
      'renamed std in a group': 'use std::{self as s};',
      'async fn': 'pub async fn f() {}',
      'async move block': 'pub fn f() { let _ = async move {}; }',
      'async block': 'pub fn f() { let _ = async {}; }',
      'async closure': 'pub fn f() { let _ = async || {}; }',
      await: 'pub fn f(x: X) { x.await; }',
      'impl Future': 'pub fn f() -> impl std::future::Future<Output = ()> { todo!() }',
      'core::future': 'use core::future::Future;',
      'grouped std::future': 'use std::{future};',
      'std::task': 'use std::task::Poll;',
      'extern crate': 'extern crate tokio;',
      'extern block': 'extern "C" { fn open(p: *const u8, f: i32) -> i32; }',
      tokio: 'pub fn f() { tokio::spawn(g()); }',
      async_trait: '#[async_trait::async_trait] pub trait T {}',
      println: 'pub fn f() { println!("x"); }',
      eprintln: 'pub fn f() { eprintln!("x"); }',
      dbg: 'pub fn f() { dbg!(1); }',
      'path attribute': '#[path = "../../../src-tauri/src/io.rs"] mod io_shim;',
      'include!': 'include!("../../outside.rs");',
      'code after a string holding //': 'pub fn f() -> &\'static str { "//" } use std::fs;',
      'code after a char literal': "pub fn f() -> char { '\"' } use std::fs;",
    };
    for (const [name, snippet] of Object.entries(cases)) {
      test(name, () => fails(withSource(snippet)));
    }
  });

  test('scans tests/ and build.rs too', () => {
    const inTests = copyCrate();
    mkdirSync(join(inTests, 'tests'));
    writeFileSync(join(inTests, 'tests', 'it.rs'), 'use std::fs;\n');
    fails(inTests);

    const withBuild = copyCrate();
    writeFileSync(join(withBuild, 'build.rs'), 'fn main() { let _ = std::env::var("X"); }\n');
    fails(withBuild);
  });

  describe('ignores prose', () => {
    const cases = {
      'line comment': '// no async fn here, and no std::fs either',
      'doc comment': '/// Never calls std::process::Command or awaits a Future.',
      'inner doc comment': '//! use std::{fs, io};',
      'block comment': '/* async move { std::net::TcpStream } */',
      'nested block comment': '/* outer /* use std::fs; */ still a comment: async fn */',
      'string literal': 'pub const S: &str = "use std::fs; async fn f() {}";',
      'raw string literal': 'pub const S: &str = r#"tokio "std::io" .await"#;',
      lifetime: "pub fn f<'a>(s: &'a str) -> &'a str { s }",
      'similar identifiers': 'pub struct FutureScan; pub fn osmosis() {} pub fn fs_like() {}',
      'std collections': 'use std::{collections::HashMap, fmt};',
    };
    for (const [name, snippet] of Object.entries(cases)) {
      test(name, () => passes(withSource(snippet)));
    }
  });

  describe('restricts dependencies to the allowlist', () => {
    const addTo = (header, line) => (toml) => `${toml}\n[${header}]\n${line}\n`;
    const cases = {
      '[dependencies]': (toml) =>
        toml.replace('[dependencies]\n', '[dependencies]\nwalkdir = "2"\n'),
      'a second [dependencies] block': addTo('dependencies', 'libc = "0.2"'),
      'quoted key': addTo('dependencies', '"nix" = "0.29"'),
      'dotted key': addTo('dependencies', 'reqwest.version = "0.12"'),
      '[build-dependencies]': addTo('build-dependencies', 'cc = "1"'),
      '[target.*.dependencies]': addTo("target.'cfg(unix)'.dependencies", 'nix = "0.29"'),
      '[target.*.build-dependencies]': addTo(
        'target."x86_64-unknown-linux-gnu".build-dependencies',
        'cc = "1"',
      ),
      '[dependencies.<name>]': addTo('dependencies.tokio', 'version = "1"'),
      'serde under another key': addTo(
        'dependencies',
        'serde2 = { package = "serde", version = "1" }',
      ),
      'another package renamed to serde': (toml) =>
        toml.replace(/^serde = .*$/m, 'serde = { package = "tokio", version = "1" }'),
      'serde from a path': (toml) => toml.replace(/^serde = .*$/m, 'serde = { path = "../evil" }'),
      'serde from git': (toml) =>
        toml.replace(/^serde = .*$/m, 'serde = { git = "https://example.com/serde" }'),
    };
    for (const [name, edit] of Object.entries(cases)) {
      test(name, () => fails(withManifest(edit)));
    }

    test('leaves [dev-dependencies] unrestricted', () =>
      passes(withManifest(addTo('dev-dependencies', 'tempfile = "3"\nproptest = "1"'))));
    test('ignores a dependency mentioned only in a comment', () =>
      passes(withManifest(addTo('dependencies', '# tokio = "1" is not allowed here'))));
  });

  test('fails when the crate is missing', () => {
    const run = gate(join(scratch, 'does-not-exist'));
    assert.notEqual(run.status, 0);
  });
});
