// @vitest-environment node
// The release policy Promote Release applies (CONTRIBUTING.md "Version bumps",
// docs/DECISIONS.md D9). The workflow keeps only the git calls, so every rule
// that decides a version is exercised here, not on a live release.
import { describe, expect, test } from 'vitest';
import { nextVersion, parseCommit } from './release-version.mjs';

const feat = { type: 'feat', breaking: false };
const fix = { type: 'fix', breaking: false };
const chore = { type: 'chore', breaking: false };
const breaking = { type: 'refactor', breaking: true };

describe('parseCommit', () => {
  test('reads the type, lower-cased, with or without a scope', () => {
    expect(parseCommit('feat: add x', '')).toEqual({ type: 'feat', breaking: false });
    expect(parseCommit('Fix(ui): y', '')).toEqual({ type: 'fix', breaking: false });
  });

  test('gives an empty type for a non-conventional subject', () => {
    expect(parseCommit('Initial commit', '')).toEqual({ type: '', breaking: false });
  });

  test('treats a ! after the type or scope as breaking', () => {
    expect(parseCommit('feat!: drop x', '').breaking).toBe(true);
    expect(parseCommit('feat(ipc)!: rename x', '').breaking).toBe(true);
  });

  test('treats a BREAKING CHANGE or BREAKING-CHANGE footer as breaking', () => {
    expect(parseCommit('feat: x', 'Why.\n\nBREAKING CHANGE: y is gone').breaking).toBe(true);
    expect(parseCommit('feat: x', 'BREAKING-CHANGE: y is gone').breaking).toBe(true);
  });

  test('does not treat the phrase in prose as breaking', () => {
    expect(parseCommit('docs: x', 'This is not a BREAKING CHANGE: just prose.').breaking).toBe(
      false,
    );
    expect(parseCommit('docs: explain BREAKING CHANGE footers', '').breaking).toBe(false);
    expect(parseCommit('fix: x', 'BREAKING CHANGE without a colon').breaking).toBe(false);
  });

  test('ignores a ! that is not part of a conventional header', () => {
    expect(parseCommit('Wow! that broke', '').breaking).toBe(false);
  });
});

describe('nextVersion', () => {
  const run = (base, commits, extra = {}) =>
    nextVersion({ base, commits, hasPreviousTag: true, override: 'auto', ...extra });

  test('the first release ships the manifest version unchanged', () => {
    expect(run('0.1.0', [feat, breaking], { hasPreviousTag: false })).toEqual({
      next: '0.1.0',
      bump: 'initial',
      inferred: 'initial',
    });
  });

  test('an explicit override still applies on the first release', () => {
    expect(run('0.1.0', [fix], { hasPreviousTag: false, override: 'minor' })).toEqual({
      next: '0.2.0',
      bump: 'minor',
      inferred: 'initial',
    });
  });

  describe('below 1.0.0', () => {
    test('a breaking change bumps minor', () => {
      expect(run('0.3.2', [fix, breaking]).next).toBe('0.4.0');
    });
    test('a feat bumps minor', () => {
      expect(run('0.3.2', [chore, feat])).toEqual({
        next: '0.4.0',
        bump: 'minor',
        inferred: 'minor',
      });
    });
    test('anything else bumps patch', () => {
      expect(run('0.3.2', [chore, fix]).next).toBe('0.3.3');
    });
  });

  describe('from 1.0.0', () => {
    test('a breaking change bumps major', () => {
      expect(run('1.4.2', [feat, breaking])).toEqual({
        next: '2.0.0',
        bump: 'major',
        inferred: 'major',
      });
    });
    test('a feat bumps minor', () => {
      expect(run('1.4.2', [fix, feat]).next).toBe('1.5.0');
    });
    test('anything else bumps patch', () => {
      expect(run('1.4.2', [chore, { type: '', breaking: false }]).next).toBe('1.4.3');
    });
  });

  test('an explicit override applies as given', () => {
    expect(run('0.3.2', [breaking], { override: 'major' })).toEqual({
      next: '1.0.0',
      bump: 'major',
      inferred: 'minor',
    });
    expect(run('1.4.2', [breaking], { override: 'patch' }).next).toBe('1.4.3');
  });

  test('rejects a base that is not X.Y.Z', () => {
    expect(() => run('0.1', [fix])).toThrow(/X\.Y\.Z/);
    expect(() => run('0.1.0-rc.1', [fix])).toThrow(/X\.Y\.Z/);
  });

  test('rejects an unknown override', () => {
    expect(() => run('0.1.0', [fix], { override: 'huge' })).toThrow(/override/);
  });
});
