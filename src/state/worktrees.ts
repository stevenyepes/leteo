import type { AgentWorktree, ScanItem, ScanReport } from '../lib/scan';

// An agent worktree is listed beside the Items inside it, such as its `target/`, and is
// sized whole (D315). These keep the two from being counted, or selected, together.

/** Whether `path` is `root` or lies inside it. */
export function isWithin(path: string, root: string): boolean {
  return path === root || path.startsWith(`${root}/`);
}

/** Whether `path` is, or lies inside, one of the worktrees at `roots`. */
export function isCovered(path: string, roots: readonly string[]): boolean {
  return roots.some((root) => isWithin(path, root));
}

/**
 * The bytes `items` hold together, each counted once: a worktree adds only what the other
 * Items inside it do not already count, and nothing when it is inside another worktree.
 */
export function bytesOnce(items: readonly ScanItem[]): number {
  const worktrees = items.filter((item) => item.agentWorktree);
  const others = items.filter((item) => !item.agentWorktree);
  const sum = (list: readonly ScanItem[]) => list.reduce((bytes, i) => bytes + i.sizeBytes, 0);
  let bytes = sum(others);
  for (const tree of worktrees) {
    if (worktrees.some((o) => o.path !== tree.path && isWithin(tree.path, o.path))) continue;
    const inside = sum(others.filter((item) => isWithin(item.path, tree.path)));
    bytes += Math.max(0, tree.sizeBytes - inside);
  }
  return bytes;
}

/** Each agent worktree of `report`, by its path, for the review sheet. */
export function worktreesByPath(report: ScanReport | null): ReadonlyMap<string, AgentWorktree> {
  const byPath = new Map<string, AgentWorktree>();
  for (const category of report?.categories ?? []) {
    for (const item of category.items) {
      if (item.agentWorktree) byPath.set(item.path, item.agentWorktree);
    }
  }
  return byPath;
}
