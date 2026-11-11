// The raw store behind ./moves: queued moves keyed by `ScanItem.path`, each to its target
// folder. It imports nothing from the other stores, so ./selection can drop a move when
// removal is ticked and ./moves can untick removal when a move is queued, without either
// importing the other. Every change publishes a new Map; a published Map is never mutated.

let queued: ReadonlyMap<string, string> = new Map();
const listeners = new Set<() => void>();

/** Replaces the queued moves and notifies every listener. */
export function publishMoves(next: ReadonlyMap<string, string>): void {
  queued = next;
  for (const listener of listeners) listener();
}

/** Calls `listener` after every publish; returns the unsubscribe. */
export function subscribeMoves(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The queued moves, `itemPath → targetDir`, in the order they were first queued. */
export function getQueuedMoves(): ReadonlyMap<string, string> {
  return queued;
}

/** Cancels the queued move of each of `paths`; publishes only when one was queued. */
export function dropMoves(paths: Iterable<string>): void {
  let next: Map<string, string> | null = null;
  for (const path of paths) {
    if (!(next ?? queued).has(path)) continue;
    next ??= new Map(queued);
    next.delete(path);
  }
  if (next !== null) publishMoves(next);
}

/** Cancels every queued move whose path `keep` rejects; publishes only when one was. */
export function keepMovesWhere(keep: (path: string) => boolean): void {
  dropMoves([...queued.keys()].filter((path) => !keep(path)));
}
