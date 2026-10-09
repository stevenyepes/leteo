import { describe, expect, it } from 'vitest';
import type { Owner, ScanItem } from '../lib/scan';
import {
  ageBucket,
  deriveTable,
  type GroupKey,
  isStaleWorktree,
  projectKeyOf,
  type SortKey,
} from './categoryTable';

const DAY = 86_400;
const NOW = 1_000 * DAY;

function item(path: string, sizeBytes: number, changes: Partial<ScanItem> = {}): ScanItem {
  return {
    path,
    category: 'build-artifacts',
    safety: 'regenerates',
    clean: { kind: 'remove-tree', path },
    sizeBytes,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'cargo-target',
    label: path,
    recurrenceTip: null,
    note: null,
    preselected: false,
    protected: false,
    sizeComplete: true,
    command: `rm -- ${path}`,
    ...changes,
  };
}

function builtDaysAgo(days: number): ScanItem['staleness'] {
  return { kind: 'evidence-mtime', file: 'target', at: NOW - days * DAY };
}

function builtAt(days: number): Partial<ScanItem> {
  return { staleness: builtDaysAgo(days) };
}

function derive(
  items: readonly ScanItem[],
  options: {
    sort?: SortKey;
    group?: GroupKey;
    query?: string;
    selection?: string[];
    protectedPaths?: string[];
  } = {},
) {
  return deriveTable({
    items,
    selection: new Set(options.selection ?? []),
    protectedPaths: options.protectedPaths ?? [],
    nowSecs: NOW,
    sort: options.sort ?? 'size',
    group: options.group ?? 'none',
    query: options.query ?? '',
    groupKeyOf: projectKeyOf,
  });
}

function listedPaths(table: ReturnType<typeof derive>): string[] {
  return table.listed.map((row) => row.item.path);
}

describe('ageBucket', () => {
  it.each([
    [0, 'under-week'],
    [6, 'under-week'],
    [7, 'weeks'],
    [29, 'weeks'],
    [30, 'months'],
    [89, 'months'],
    [90, 'over-months'],
    [null, 'unknown'],
  ] as const)('puts %s days in %s', (days, bucket) => {
    expect(ageBucket(days)).toBe(bucket);
  });
});

describe('deriveTable rows', () => {
  it('measures age in whole days, and none for unknown staleness', () => {
    const table = derive([
      item('/w/a', 1, { staleness: builtDaysAgo(3) }),
      item('/w/b', 1, { staleness: { kind: 'explicit', at: NOW - 10 * DAY - 1 } }),
      item('/w/c', 1),
    ]);
    expect(table.listed.map((row) => row.ageDays)).toEqual([3, 10, null]);
  });

  it('gives each row its share of every Item, the search notwithstanding', () => {
    const table = derive([item('/w/big', 300), item('/w/small', 100)], { query: 'small' });
    expect(table.listed.map((row) => row.share)).toEqual([0.25]);
  });

  it('gives a share of 0 when every Item is empty', () => {
    expect(derive([item('/w/a', 0)]).listed[0]?.share).toBe(0);
  });

  it('marks a row protected by the Scan or by a current protected path', () => {
    const table = derive(
      [item('/w/a', 3, { protected: true }), item('/w/b/target', 2), item('/w/c', 1)],
      { protectedPaths: ['/w/b'] },
    );
    expect(table.listed.map((row) => row.protected)).toEqual([true, true, false]);
  });

  it('marks the selected rows', () => {
    const table = derive([item('/w/a', 2), item('/w/b', 1)], { selection: ['/w/b'] });
    expect(table.listed.map((row) => row.selected)).toEqual([false, true]);
  });
});

describe('deriveTable sort', () => {
  const items = [
    item('/w/mid', 200, { staleness: builtDaysAgo(10) }),
    item('/w/unknown', 500),
    item('/w/old', 100, { staleness: builtDaysAgo(40) }),
    item('/w/b-tie', 300, { staleness: builtDaysAgo(10) }),
    item('/w/a-tie', 300, { staleness: builtDaysAgo(10) }),
  ];

  it('sorts by size, largest first, ties by path', () => {
    expect(listedPaths(derive(items, { sort: 'size' }))).toEqual([
      '/w/unknown',
      '/w/a-tie',
      '/w/b-tie',
      '/w/mid',
      '/w/old',
    ]);
  });

  it('sorts by path in code-point order', () => {
    const table = derive([item('/w/b', 1), item('/w/B', 1), item('/w/a', 1)], { sort: 'path' });
    expect(listedPaths(table)).toEqual(['/w/B', '/w/a', '/w/b']);
  });

  it('sorts by age, oldest first, ties by path, unknown age last', () => {
    expect(listedPaths(derive(items, { sort: 'age' }))).toEqual([
      '/w/old',
      '/w/a-tie',
      '/w/b-tie',
      '/w/mid',
      '/w/unknown',
    ]);
  });

  it('sorts several unknown ages by path', () => {
    const table = derive([item('/w/z', 1), item('/w/y', 9), item('/w/x', 1, builtAt(2))], {
      sort: 'age',
    });
    expect(listedPaths(table)).toEqual(['/w/x', '/w/y', '/w/z']);
  });
});

describe('deriveTable search', () => {
  const items = [item('/w/Alpha/target', 3), item('/w/beta/target', 2), item('/w/gamma', 1)];

  it('matches a path substring case-insensitively', () => {
    expect(listedPaths(derive(items, { query: 'aLPHA' }))).toEqual(['/w/Alpha/target']);
    expect(listedPaths(derive(items, { query: 'TARGET' }))).toEqual([
      '/w/Alpha/target',
      '/w/beta/target',
    ]);
  });

  it('lists every Item for an empty or blank query', () => {
    expect(derive(items, { query: '' }).listed).toHaveLength(3);
    expect(derive(items, { query: '   ' }).listed).toHaveLength(3);
  });

  it('lists nothing, in no group, when nothing matches', () => {
    const table = derive(items, { query: 'delta' });
    expect(table.listed).toEqual([]);
    expect(table.groups).toEqual([]);
  });
});

describe('deriveTable group', () => {
  function owned(group: string | null): Owner {
    return { kind: 'repo', group, worktree: null };
  }

  it('puts every row in one group when not grouping', () => {
    const table = derive([item('/w/a', 1), item('/w/b', 2)]);
    expect(table.groups).toHaveLength(1);
    expect(table.groups[0]?.totalBytes).toBe(3);
    expect(table.groups[0]?.rows.map((row) => row.item.path)).toEqual(['/w/b', '/w/a']);
  });

  it('keys a project by owner.group, then project.repoRoot, else No project', () => {
    expect(projectKeyOf(item('/w/a', 1, { owner: owned('/r/one') }))).toBe('/r/one');
    expect(
      projectKeyOf(
        item('/w/a', 1, { owner: owned(null), project: { kind: 'repo', repoRoot: '/r/two' } }),
      ),
    ).toBe('/r/two');
    expect(
      projectKeyOf(item('/w/a', 1, { project: { kind: 'agent-checkout', repoRoot: null } })),
    ).toBeNull();
    const ownerless = item('/w/a', 1);
    expect('owner' in ownerless).toBe(false);
    expect(projectKeyOf(ownerless)).toBeNull();
  });

  it('groups by project, largest first, ties by key, No project last', () => {
    const table = derive(
      [
        item('/w/loose', 900),
        item('/r/small/target', 10, { owner: owned('/r/small') }),
        item('/r/big/a', 50, { owner: owned(null), project: { kind: 'repo', repoRoot: '/r/big' } }),
        item('/r/big/b', 70, { owner: owned('/r/big') }),
        item('/r/b-tie/x', 10, { project: { kind: 'repo', repoRoot: '/r/b-tie' } }),
      ],
      { group: 'project', sort: 'path' },
    );
    expect(table.groups.map((g) => [g.label, g.totalBytes])).toEqual([
      ['/r/big', 120],
      ['/r/b-tie', 10],
      ['/r/small', 10],
      ['No project', 900],
    ]);
    expect(table.groups[0]?.rows.map((row) => row.item.path)).toEqual(['/r/big/a', '/r/big/b']);
  });

  it('groups by age in fixed bucket order, omitting empty buckets', () => {
    const table = derive(
      [
        item('/w/unknown', 1),
        item('/w/ancient', 1, builtAt(400)),
        item('/w/fresh', 1, builtAt(6)),
        item('/w/week', 1, builtAt(7)),
        item('/w/older', 1, builtAt(500)),
      ],
      { group: 'age', sort: 'path' },
    );
    expect(table.groups.map((g) => [g.key, g.label, g.rows.map((row) => row.item.path)])).toEqual([
      ['under-week', 'Under a week', ['/w/fresh']],
      ['weeks', '1–4 weeks', ['/w/week']],
      ['over-months', 'Over 3 months', ['/w/ancient', '/w/older']],
      ['unknown', 'Unknown age', ['/w/unknown']],
    ]);
  });

  it('labels the 1–3 months bucket', () => {
    const table = derive([item('/w/a', 1, builtAt(30))], { group: 'age' });
    expect(table.groups.map((g) => g.label)).toEqual(['1–3 months']);
  });
});

describe('deriveTable ambersListed', () => {
  it('counts the listed Items that are not emerald', () => {
    const items = [
      item('/w/amber-one', 1, { safety: 'your-call' }),
      item('/w/amber-two', 1, { safety: 'your-call' }),
      item('/w/emerald', 1),
    ];
    expect(derive(items).ambersListed).toBe(2);
    expect(derive(items, { query: 'one' }).ambersListed).toBe(1);
  });
});

describe('deriveTable willRun', () => {
  const items = [
    item('/w/small', 1, {
      command: 'cargo clean --manifest-path /w/small/Cargo.toml',
      ...builtAt(5),
    }),
    item('/w/big', 9),
    item('/w/mid', 5, { safety: 'your-call', ...builtAt(40) }),
    item('/w/unselected', 7),
  ];
  const selection = ['/w/small', '/w/big', '/w/mid', '/elsewhere/other'];

  it('lists the verbatim command of every selected Item in sort order', () => {
    expect(derive(items, { selection }).willRun).toEqual([
      'rm -- /w/big',
      'rm -- /w/mid',
      'cargo clean --manifest-path /w/small/Cargo.toml',
    ]);
    expect(derive(items, { selection, sort: 'path' }).willRun).toEqual([
      'rm -- /w/big',
      'rm -- /w/mid',
      'cargo clean --manifest-path /w/small/Cargo.toml',
    ]);
    expect(derive(items, { selection, sort: 'age' }).willRun).toEqual([
      'rm -- /w/mid',
      'cargo clean --manifest-path /w/small/Cargo.toml',
      'rm -- /w/big',
    ]);
  });

  it('keeps a selected Item the search hides', () => {
    const table = derive(items, { selection, query: 'big' });
    expect(listedPaths(table)).toEqual(['/w/big']);
    expect(table.willRun).toEqual([
      'rm -- /w/big',
      'rm -- /w/mid',
      'cargo clean --manifest-path /w/small/Cargo.toml',
    ]);
  });

  it('ignores grouping', () => {
    const grouped = derive(
      [
        item('/w/a', 1, { project: { kind: 'repo', repoRoot: '/r/a' } }),
        item('/w/b', 2, { project: { kind: 'repo', repoRoot: '/r/b' } }),
        item('/w/c', 3, { project: { kind: 'repo', repoRoot: '/r/a' } }),
      ],
      { selection: ['/w/a', '/w/b', '/w/c'], group: 'project' },
    );
    expect(grouped.willRun).toEqual(['rm -- /w/c', 'rm -- /w/b', 'rm -- /w/a']);
  });

  it('is empty when nothing is selected', () => {
    expect(derive(items).willRun).toEqual([]);
  });
});

describe('isStaleWorktree', () => {
  const STALE_AFTER_DAYS = 14;

  function worktreeItem(
    gitdirMissing: boolean,
    lastCommitAt: number | null,
    staleness: ScanItem['staleness'],
  ): ScanItem {
    return item('/wt/target', 1024, {
      staleness,
      owner: { kind: 'worktree', group: '/r', worktree: { gitdirMissing, lastCommitAt } },
    });
  }

  function stale(target: ScanItem): boolean {
    return isStaleWorktree(target, NOW, STALE_AFTER_DAYS);
  }

  it('flags a worktree whose gitdir is missing', () => {
    expect(stale(worktreeItem(true, NOW - DAY, builtDaysAgo(1)))).toBe(true);
  });

  it('takes the later of the last commit and the build time', () => {
    expect(stale(worktreeItem(false, NOW - 3 * DAY, builtDaysAgo(1)))).toBe(false);
    expect(stale(worktreeItem(false, NOW - 20 * DAY, builtDaysAgo(20)))).toBe(true);
    expect(stale(worktreeItem(false, NOW - 3 * DAY, builtDaysAgo(20)))).toBe(false);
    expect(stale(worktreeItem(false, null, builtDaysAgo(20)))).toBe(true);
    expect(stale(worktreeItem(false, NOW - 20 * DAY, builtDaysAgo(3)))).toBe(false);
  });

  it('does not flag exactly the threshold', () => {
    const item14 = worktreeItem(false, NOW - 14 * DAY, { kind: 'explicit', at: NOW - 14 * DAY });
    expect(stale(item14)).toBe(false);
    expect(isStaleWorktree(item14, NOW + 1, STALE_AFTER_DAYS)).toBe(true);
  });

  it('does not flag a worktree when nothing is known', () => {
    expect(stale(worktreeItem(false, null, { kind: 'unknown' }))).toBe(false);
  });

  it('never flags an Item outside a linked worktree', () => {
    const repo = item('/r/target', 1, {
      staleness: builtDaysAgo(100),
      owner: { kind: 'repo', group: '/r', worktree: null },
    });
    expect(stale(repo)).toBe(false);
    expect(stale(item('/w/target', 1, { staleness: builtDaysAgo(100) }))).toBe(false);
    expect(stale(item('/w/target', 1, { staleness: builtDaysAgo(100), owner: null }))).toBe(false);
  });

  it('reads the threshold from its argument', () => {
    const target = worktreeItem(false, NOW - 3 * DAY, { kind: 'unknown' });
    expect(isStaleWorktree(target, NOW, STALE_AFTER_DAYS)).toBe(false);
    expect(isStaleWorktree(target, NOW, 2)).toBe(true);
  });

  it('counts a commit ahead of now as no age', () => {
    expect(stale(worktreeItem(false, NOW + DAY, { kind: 'unknown' }))).toBe(false);
  });
});
