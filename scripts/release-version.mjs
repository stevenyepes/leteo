// The version policy Promote Release applies, kept out of the workflow so a
// test can pin it (scripts/release-version.test.mjs). The workflow does the git
// calls and hands the parsed commits here. The policy itself is recorded in
// CONTRIBUTING.md "Version bumps" and docs/DECISIONS.md D9.
//
// No imports at all: it runs before `npm ci`, straight from the checkout.

const BUMPS = ['patch', 'minor', 'major'];

// `{ type, breaking }` for one commit. The type is '' when the subject is not a
// conventional header. Breaking means a `!` before the colon, or a
// `BREAKING CHANGE:` / `BREAKING-CHANGE:` footer line. The phrase anywhere else
// in the body is prose, not a footer.
export function parseCommit(subject, body = '') {
  const header = subject.match(/^(\w+)(?:\([^)]*\))?(!)?:/);
  return {
    type: header ? header[1].toLowerCase() : '',
    breaking: Boolean(header?.[2]) || /^BREAKING[ -]CHANGE: /m.test(body),
  };
}

// The level the commits call for. Below 1.0.0 a breaking change is a minor bump,
// as semver allows for 0.x, so a breaking commit never jumps to 1.0.0 by itself.
function inferBump(major, commits) {
  if (commits.some((c) => c.breaking)) return major === 0 ? 'minor' : 'major';
  if (commits.some((c) => c.type === 'feat')) return 'minor';
  return 'patch';
}

// `{ next, bump, inferred }` for a release from `base`, the manifest version.
// With no previous tag nothing has shipped yet, so `auto` ships `base` as it is
// (bump 'initial'). An explicit override always applies as given.
export function nextVersion({ base, commits, hasPreviousTag, override = 'auto' }) {
  if (!/^\d+\.\d+\.\d+$/.test(base)) {
    throw new Error(`manifest version "${base}" is not X.Y.Z`);
  }
  if (override !== 'auto' && !BUMPS.includes(override)) {
    throw new Error(`override "${override}" is not auto, ${BUMPS.join(', ')}`);
  }
  const [major, minor, patch] = base.split('.').map(Number);
  const inferred = hasPreviousTag ? inferBump(major, commits) : 'initial';
  const bump = override === 'auto' ? inferred : override;
  const next = {
    initial: base,
    major: `${major + 1}.0.0`,
    minor: `${major}.${minor + 1}.0`,
    patch: `${major}.${minor}.${patch + 1}`,
  }[bump];
  return { next, bump, inferred };
}
