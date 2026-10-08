import { Channel, invoke } from '@tauri-apps/api/core';
import type { NavId } from '../nav';
import type { Volume } from './volumes';

// Sizes below are bytes; u64 on the Rust side, exact in a JS number below 2^53 (~9 PB).

/** The rail screen an Item is listed under; its id equals the rail's `NavId`. */
export type Category = Exclude<NavId, 'overview' | 'history'>;

/** Emerald `regenerates` may be pre-selected; amber `your-call` never is. */
export type Safety = 'regenerates' | 'your-call';

/** A root operation, run through polkit; its Step is always a Gate. */
export type PrivilegedOp =
  | { op: 'paccache-trim'; keep: number; keepUninstalled: number }
  | { op: 'journal-vacuum'; maxSizeBytes: number }
  | { op: 'remove-orphans'; packages: string[] }
  | { op: 'flatpak-uninstall-unused' }
  | { op: 'coredump-clean' }
  | { op: 'snapper-delete'; config: string; ids: number[] }
  | { op: 'docker-prune'; all: boolean };

/** How an Item is removed. */
export type CleanMethod =
  | { kind: 'tool-command'; argv: string[] }
  | { kind: 'remove-tree'; path: string }
  | { kind: 'privileged'; op: PrivilegedOp };

/** When an Item was last put to use. Times are Unix seconds. */
export type Staleness =
  | { kind: 'evidence-mtime'; file: string; at: number }
  | { kind: 'explicit'; at: number }
  | { kind: 'unknown' };

/** Which kind of checkout an Item sits in: what the owner badges show. */
export type ProjectGroup =
  | { kind: 'agent-checkout'; repoRoot: string | null }
  | { kind: 'worktree'; repoRoot: string; worktreeOf: string }
  | { kind: 'repo'; repoRoot: string };

/** A hint for keeping a kind of space from growing back. */
export interface RecurrenceTip {
  text: string;
  /** The config or command that applies it. */
  snippet: string;
}

/** One concrete path inside a Category, with its size and how it is removed. */
export interface Item {
  path: string;
  category: Category;
  safety: Safety;
  clean: CleanMethod;
  sizeBytes: number;
  staleness: Staleness;
  /** Whether whatever owned it is gone. */
  orphaned: boolean;
  /** The checkout it sits in; `null` outside any repository or agent checkout. */
  project: ProjectGroup | null;
  /** The id of the detector that found it. */
  detector: string;
  /** The detector's label: the finer kind within the Category. */
  label: string;
  recurrenceTip: RecurrenceTip | null;
  /** A caution shown beside the Item, such as "Close Firefox first.". */
  note: string | null;
}

/** One Item as a Scan lists it: the Item's fields, flat, beside its own. */
export interface ScanItem extends Item {
  /** Only Items that regenerate are ever pre-selected. */
  preselected: boolean;
  /** False when something inside could not be read, so `sizeBytes` is a lower bound. */
  sizeComplete: boolean;
  /** The exact shell-quoted line that removes it, built by core. Show verbatim. */
  command: string;
}

/** One measurement parsed from a probe's output. */
export interface ProbeReading {
  label: string;
  sizeBytes: number;
}

/** What one detector found in a Scan. */
export interface CategoryResult {
  /** The detector's id, or `cache-remainder`. */
  id: string;
  category: Category;
  label: string;
  /** Largest first, then by path. */
  items: ScanItem[];
  /** Empty for detectors that are not probes. */
  readings: ProbeReading[];
  /** The sum of its Items and readings. */
  totalBytes: number;
  /** Why its probe failed, if it did. */
  error: string | null;
  /** Why its probe could not look, such as a root-only socket; not an error. */
  denied: DeniedReason | null;
}

export type DeniedReason = 'permission-denied' | 'unreadable';

/** A path the walk could not read. */
export interface DeniedPath {
  path: string;
  reason: DeniedReason;
  /** Its owner's uid, when known. */
  uid: number | null;
  /** Its permission bits (`mode & 0o7777`), when known. */
  mode: number | null;
}

/** Which projects on the scanned Volume pin each toolchain version (D15). Covers only this Volume. */
export interface PinIndex {
  /** tool → version → project paths. */
  pinned: Record<string, Record<string, string[]>>;
  /** tool → projects with a pin for it that could not be read. */
  unknown: Record<string, string[]>;
  /** Projects with a pin file whose tool could not be told. */
  unknownAnyTool: string[];
}

/** What a completed Scan of one Volume found. */
export interface ScanReport {
  volume: Volume;
  /** One per detector, in registry order, then `cache-remainder` last. */
  categories: CategoryResult[];
  /** Sorted by path. */
  denied: DeniedPath[];
  /**
   * Used space the full Scan's walk counted outside every Item. Probe readings
   * are not subtracted, and a rescan does not change it.
   */
  unclaimedBytes: number;
  durationMs: number;
  /** Whether snapper has a config on this machine (not per Volume). */
  snapperConfigured: boolean;
  pins: PinIndex;
}

/** How a Scan ended. A cancelled Scan reports nothing. */
export type ScanOutcome = { outcome: 'completed'; report: ScanReport } | { outcome: 'cancelled' };

/** How a rescan ended. A cancelled rescan leaves the earlier result standing. */
export type RescanOutcome =
  | { outcome: 'completed'; category: CategoryResult }
  | { outcome: 'cancelled' };

/** How far a running Scan has got. */
export interface ScanProgress {
  /** Entries seen so far: files, directories, symlinks and others. */
  files: number;
  /** On-disk bytes counted so far. */
  bytes: number;
  /** The last directory listed. */
  currentPath: string;
}

function progressChannel(onProgress: (p: ScanProgress) => void): Channel<ScanProgress> {
  const channel = new Channel<ScanProgress>();
  channel.onmessage = onProgress;
  return channel;
}

/** Scans the Volume whose UUID is `volumeId`, sending its progress to `onProgress`. */
export async function startScan(
  volumeId: string,
  onProgress: (p: ScanProgress) => void,
): Promise<ScanOutcome> {
  return invoke<ScanOutcome>('start_scan', { volumeId, onProgress: progressChannel(onProgress) });
}

/** Stops the running Scan or rescan; resolves `false` when nothing runs. */
export async function cancelScan(): Promise<boolean> {
  return invoke<boolean>('cancel_scan');
}

/** Rescans one Category of the last Scan, by its detector id. */
export async function rescanCategory(
  categoryId: string,
  onProgress: (p: ScanProgress) => void,
): Promise<RescanOutcome> {
  return invoke<RescanOutcome>('rescan_category', {
    categoryId,
    onProgress: progressChannel(onProgress),
  });
}
