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
  | { op: 'docker-prune'; all: boolean }
  /** Read-only: the helper lists every snapper config's snapshots (D240). */
  | { op: 'snapshot-list' }
  /** Read-only: the helper reads every btrfs filesystem's qgroups (D240). */
  | { op: 'qgroup-show' };

/** One link that hands the user to Steam, shown as a button. */
export interface SteamAction {
  /** The button's text. */
  label: string;
  /** The `steam://` URL it opens. */
  url: string;
}

/** How an Item is removed. */
export type CleanMethod =
  | { kind: 'tool-command'; argv: string[] }
  /** A tool command that names no tree, run only on the `path` a probe of the tool reported. */
  | { kind: 'tool-command-at'; argv: string[]; path: string }
  | { kind: 'remove-tree'; path: string }
  /** `chmod -R u+w` then `rm -rf` of `path`: a tree its tool writes read-only. */
  | { kind: 'remove-read-only-tree'; path: string }
  | { kind: 'privileged'; op: PrivilegedOp }
  /** Nothing Leteo runs: the user acts in Steam (D272). */
  | { kind: 'in-steam'; actions: SteamAction[] };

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

/** The kind of Owner an Item has. */
export type OwnerKind = 'repo' | 'worktree' | 'agent-checkout' | 'build-leftover';

/** What the Scan knows about a linked worktree's recent use. */
export interface WorktreeActivity {
  gitdirMissing: boolean;
  /** Unix seconds. */
  lastCommitAt: number | null;
}

/** Who a Build artifacts Item belongs to, for grouping. */
export interface Owner {
  kind: OwnerKind;
  /**
   * The path Items are grouped under: the PKGBUILD dir for a Build leftover,
   * else the main repository of a worktree, else the repository root.
   */
  group: string | null;
  /** Set when the Item lies in a linked git worktree. */
  worktree: WorktreeActivity | null;
}

/** Which version manager installed a toolchain. */
export type ToolchainManager = 'mise' | 'asdf' | 'nvm' | 'pyenv' | 'sdkman' | 'rustup';

/** One installed toolchain version, and whether any project pins it. */
export interface Toolchain {
  manager: ToolchainManager;
  /** Canonical tool name, e.g. "node", "python", "rust", "java". */
  tool: string;
  /** The version directory's name, as on disk (e.g. "v20.11.0"). */
  version: string;
  /** The version directory's mtime, Unix seconds; `null` when not known. */
  installedAt: number | null;
  /** No project on the scanned Volume pins it, and it is not the global default. */
  unpinned: boolean;
}

/** A hint for keeping a kind of space from growing back. */
export interface RecurrenceTip {
  text: string;
  /** The config or command that applies it. */
  snippet: string;
}

/** What snapper says about one snapshot, shown in the Snapshots table. */
export interface SnapshotMeta {
  /** The snapper config it belongs to, such as `root`. */
  config: string;
  /** Its number within that config. */
  number: number;
  /** `single`, `pre` or `post`, as snapper wrote it. */
  kind: string;
  /** When it was taken: display text, local time as snapper wrote it. */
  date: string;
  /** Its description, which may be empty. */
  description: string;
  /** Its cleanup algorithm, empty for none. */
  cleanup: string;
  /** The `pre` snapshot a `post` snapshot pairs with, if any. */
  preNumber: number | null;
}

/** The Steam game an Item is, shown in the games table. */
export interface SteamGame {
  /** Its Steam app id. */
  appid: number;
  /** Its name, as its app manifest gives it. */
  name: string;
  /** The Steam library folder it is installed in. */
  library: string;
}

/** What git says about the agent worktree an Item is. */
export interface AgentWorktree {
  /** The main repository it is a worktree of. */
  main: string;
  /** The branch it has checked out, which its removal keeps; `null` when detached or unknown. */
  branch: string | null;
  /** How many of its commits no remote-tracking branch holds; `null` when unknown. */
  unpushed: number | null;
  /**
   * The ignored files and folders in it that are not known build output, relative to it.
   * Its removal deletes them, so each is shown before the user agrees.
   */
  ignored: string[];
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
  /** Set by Build artifacts only. Optional: Scans cached by older builds lack it. */
  owner?: Owner | null;
  /**
   * Why this Item cannot be selected, shown in place of its toggle, such as a missing
   * tool. `null` for an Item that may be selected. An unavailable Item is never
   * pre-selected and a Plan refuses it.
   */
  unavailable: string | null;
  /**
   * Set only for a toolchain version directory. Optional: Scans cached by older
   * builds lack it.
   */
  toolchain?: Toolchain | null;
  /**
   * Set only for an Item of the Snapshots listing. Optional: Scans cached by older
   * builds lack it.
   */
  snapshot?: SnapshotMeta | null;
  /**
   * Set only for an Item of the Steam games pass. Optional: Scans cached by older
   * builds lack it.
   */
  game?: SteamGame | null;
  /**
   * Set only for an Item of the agent worktrees pass. Its size includes the Items listed
   * inside it. Optional: Scans cached by older builds lack it.
   */
  agentWorktree?: AgentWorktree | null;
}

/** One Item as a Scan lists it: the Item's fields, flat, beside its own. */
export interface ScanItem extends Item {
  /** Only Items that regenerate, and are not protected, are ever pre-selected. */
  preselected: boolean;
  /**
   * Whether it is, is under, or holds one of the user's protected paths at Scan time.
   * A protected Item is never pre-selected, and the selection refuses it.
   */
  protected: boolean;
  /** False when something inside could not be read, so `sizeBytes` is a lower bound. */
  sizeComplete: boolean;
  /**
   * True when a folder it removes, or one inside it, is non-empty and read-only to its owner,
   * so removing it may fail partway. A warning only: it never changes the command or
   * pre-selection. Optional: Scans cached by older builds lack it.
   */
  readOnlyDirs?: boolean;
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
  /** When the Scan started, in Unix seconds; taken before the walk. */
  scannedAt: number;
  /** Whether snapper has a config on this machine (not per Volume). */
  snapperConfigured: boolean;
  pins: PinIndex;
}

/** The last completed Scan of a Volume, as cached on disk. */
export interface CachedScan {
  report: ScanReport;
  /** Seconds after `report.scannedAt` at which the Scan is shown as stale. */
  staleAfterSecs: number;
  /**
   * The current Settings' pre-selection threshold, in days. The cached `preselected` flags
   * were judged under the threshold of their Scan, so re-apply this one with `preselectedAt`.
   */
  staleAfterDays: number;
}

/** Mirrors leteo-core's `Settings::default().scan_stale_after_secs()` until Settings has IPC. */
export const DEFAULT_SCAN_STALE_AFTER_SECS = 24 * 3600;

/**
 * How a Scan ended. A cancelled Scan reports nothing here; what its progress showed is kept
 * by the store as incomplete, display-only figures, never Plan input.
 */
export type ScanOutcome = { outcome: 'completed'; report: ScanReport } | { outcome: 'cancelled' };

/** How a rescan ended. A cancelled rescan leaves the earlier result standing. */
export type RescanOutcome =
  { outcome: 'completed'; category: CategoryResult } | { outcome: 'cancelled' };

/**
 * One Category's early total, measured whole at its known locations (pacman cache, journal,
 * `~/.cache`, a probe such as `docker system df`) while the full walk still runs. Display only:
 * a Plan is built from a completed Scan, never from these.
 */
export interface FoundSoFar {
  /** The detector's id, or `cache-remainder`, as in {@link CategoryResult.id}. */
  id: string;
  category: Category;
  label: string;
  totalBytes: number;
  /** False when something inside could not be read or its probe failed: a lower bound. */
  sizeComplete: boolean;
}

/** How far a running Scan has got. */
export interface ScanProgress {
  /** Entries seen so far: files, directories, symlinks and others. */
  files: number;
  /** On-disk bytes counted so far. */
  bytes: number;
  /** The last directory listed. */
  currentPath: string;
  /** Milliseconds since the Scan started. */
  elapsedMs: number;
  /** The Volume's used bytes when the Scan started; `bytes` is shown as about a share of it. */
  usedBytes: number;
  /** Early findings that arrived since the previous message; usually empty. */
  found: FoundSoFar[];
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

const SECS_PER_DAY = 86_400;

/**
 * Whether `item` starts ticked when its Category opens, judged as of `now` in Unix seconds.
 * Mirrors leteo-core's `preselected` in `crates/leteo-core/src/domain/preselect.rs` exactly,
 * so a changed threshold can be re-applied to a held Scan: amber never; orphaned always;
 * otherwise only when unused for strictly more than `staleAfterDays`. `unknown` staleness
 * never counts as stale. Pass the report's `scannedAt` as `now`, never `Date.now()`.
 */
export function preselectedAt(
  item: Pick<Item, 'safety' | 'orphaned' | 'staleness'>,
  now: number,
  staleAfterDays: number,
): boolean {
  if (item.safety === 'your-call') return false;
  if (item.orphaned) return true;
  if (item.staleness.kind === 'unknown') return false;
  // A timestamp ahead of `now` counts as zero age, as `Staleness::age_secs` does.
  const age = Math.max(0, now - item.staleness.at);
  return age > staleAfterDays * SECS_PER_DAY;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isFiniteNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

function isStaleness(value: unknown): boolean {
  if (!isRecord(value)) return false;
  switch (value.kind) {
    case 'evidence-mtime':
      return typeof value.file === 'string' && isFiniteNumber(value.at);
    case 'explicit':
      return isFiniteNumber(value.at);
    case 'unknown':
      return true;
    default:
      return false;
  }
}

function isAgentWorktree(value: unknown): boolean {
  return (
    isRecord(value) &&
    typeof value.main === 'string' &&
    (value.branch === null || typeof value.branch === 'string') &&
    (value.unpushed === null || isFiniteNumber(value.unpushed)) &&
    Array.isArray(value.ignored) &&
    value.ignored.every((path) => typeof path === 'string')
  );
}

function isScanItem(value: unknown): boolean {
  return (
    isRecord(value) &&
    typeof value.path === 'string' &&
    typeof value.command === 'string' &&
    typeof value.safety === 'string' &&
    typeof value.preselected === 'boolean' &&
    typeof value.protected === 'boolean' &&
    typeof value.sizeComplete === 'boolean' &&
    (value.readOnlyDirs === undefined || typeof value.readOnlyDirs === 'boolean') &&
    (value.agentWorktree === undefined ||
      value.agentWorktree === null ||
      isAgentWorktree(value.agentWorktree)) &&
    typeof value.orphaned === 'boolean' &&
    (value.unavailable === null || typeof value.unavailable === 'string') &&
    isStaleness(value.staleness) &&
    isFiniteNumber(value.sizeBytes) &&
    isRecord(value.clean) &&
    typeof value.clean.kind === 'string'
  );
}

function isCategoryResult(value: unknown): boolean {
  return (
    isRecord(value) &&
    typeof value.id === 'string' &&
    typeof value.category === 'string' &&
    typeof value.label === 'string' &&
    isFiniteNumber(value.totalBytes) &&
    (value.error === null || typeof value.error === 'string') &&
    Array.isArray(value.items) &&
    value.items.every(isScanItem)
  );
}

function isDeniedPath(value: unknown): boolean {
  return isRecord(value) && typeof value.path === 'string' && typeof value.reason === 'string';
}

/**
 * Whether `value` has the shape of a CachedScan in every field the Overview and the
 * selection read. The cache is read back from disk, so it may predate a change of shape.
 */
export function isCachedScan(value: unknown): value is CachedScan {
  if (
    !isRecord(value) ||
    !isFiniteNumber(value.staleAfterSecs) ||
    !isFiniteNumber(value.staleAfterDays)
  ) {
    return false;
  }
  const report = value.report;
  if (!isRecord(report)) return false;
  const volume = report.volume;
  return (
    isRecord(volume) &&
    typeof volume.uuid === 'string' &&
    typeof volume.fsType === 'string' &&
    isFiniteNumber(volume.sizeBytes) &&
    isFiniteNumber(volume.usedBytes) &&
    isFiniteNumber(volume.availBytes) &&
    isFiniteNumber(report.scannedAt) &&
    typeof report.snapperConfigured === 'boolean' &&
    Array.isArray(report.categories) &&
    report.categories.every(isCategoryResult) &&
    Array.isArray(report.denied) &&
    report.denied.every(isDeniedPath)
  );
}

/**
 * The cached last Scan of the Volume whose UUID is `volumeId`; `null` when there is none,
 * or when the cache holds a Scan of an unexpected shape, which is logged.
 */
export async function loadCachedScan(volumeId: string): Promise<CachedScan | null> {
  const cached = await invoke<unknown>('load_cached_scan', { volumeId });
  if (cached === null) return null;
  if (!isCachedScan(cached)) {
    console.error('[leteo] discarding a cached Scan of an unexpected shape');
    return null;
  }
  return cached;
}
