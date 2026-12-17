import { invoke } from '@tauri-apps/api/core';
import type { GateSkipReason } from './run';
import type { CategoryResult, PrivilegedOp } from './scan';

/** A snapper config that could not be listed. */
export interface FailedTarget {
  /** The snapper config's name. */
  target: string;
  /**
   * The exit status of `snapper list`; `null` when it was killed by a signal, or when it
   * exited 0 but its output did not parse.
   */
  status: number | null;
  /** Its stderr, or why its output did not parse. */
  stderr: string;
}

/** One snapper config of the listing, listed or failed, and the subvolume it snapshots. */
export interface SnapperConfig {
  /** The snapper config's name. */
  config: string;
  /** Its `SUBVOLUME`; `null` when it could not be read. */
  subvolume: string | null;
}

/** What the qgroup reading said about btrfs quotas, across every filesystem. */
export type QuotaState =
  /** Quotas are on for at least one filesystem; `inconsistent` means sizes may be stale. */
  | { state: 'on'; inconsistent: boolean }
  /** Quotas are on for no filesystem, so no snapshot has a size. */
  | { state: 'off' }
  /** There is no qgroup reading. */
  | { state: 'unread' }
  /** A filesystem's reading failed or did not parse; one failure per line, by mount point. */
  | { state: 'failed'; stderr: string };

/** One snapshot subvolume as the raw btrfs listing shows it. */
export interface RawSubvolume {
  /** The btrfs subvolume ID. */
  id: number;
  /** Its path relative to the filesystem's top level. */
  path: string;
}

/** The snapshot subvolumes of one btrfs filesystem, or why they could not be listed. */
export type RawListing =
  | { state: 'listed'; subvolumes: RawSubvolume[] }
  /** `status` is `null` when it was killed by a signal, or exited 0 but did not parse. */
  | { state: 'failed'; status: number | null; stderr: string };

/** One btrfs filesystem's snapshot subvolumes, without snapper. */
export interface RawFilesystem {
  /** Where it is mounted. */
  mount: string;
  /** Its filesystem UUID. */
  uuid: string;
  listing: RawListing;
}

/** What the Snapshots screen shows. */
export type SnapshotsView =
  /**
   * Snapper is configured: one Item per snapshot of every config that listed, in the
   * `snapper` Category; the configs that failed are listed, never hidden. `configs` holds
   * every config of the listing, in its order, failed ones included.
   */
  | {
      source: 'snapper';
      category: CategoryResult;
      failed: FailedTarget[];
      quotas: QuotaState;
      configs: SnapperConfig[];
    }
  /** No snapper: each btrfs filesystem's snapshot subvolumes, read-only. */
  | { source: 'btrfs'; filesystems: RawFilesystem[] };

/**
 * What one listing of the snapshots gave back. `skipped` means nothing was listed: the helper
 * is missing, or polkit dismissed or denied the listing's launch.
 */
export type SnapshotsOutcome =
  { state: 'listed'; view: SnapshotsView } | { state: 'skipped'; reason: GateSkipReason };

/**
 * Lists the snapshots through the helper, behind polkit, placed on the Volume `volumeId`: the
 * snapper Category goes into Rust's Scan of that Volume, or, when none ran this session, into a
 * stand-in holding the freshly listed snapshots alone. Rejects with a message while a Run or Scan
 * is busy, or when no Volume has `volumeId`.
 */
export async function listSnapshots(volumeId: string): Promise<SnapshotsOutcome> {
  return invoke<SnapshotsOutcome>('list_snapshots', { volumeId });
}

/** What the List snapshots Gate runs as root, as Rust launches it. */
export interface ListingGate {
  /** The argv that starts the helper as root. */
  launch: string[];
  /** Every op one listing may launch, each in its own launch, in order. */
  ops: PrivilegedOp[];
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

// A listing launches query ops only, and they carry no field but `op`.
function isListingOp(value: unknown): value is PrivilegedOp {
  return (
    isRecord(value) &&
    Object.keys(value).length === 1 &&
    (value.op === 'snapshot-list' || value.op === 'qgroup-show')
  );
}

/** Whether `value` has the shape of a ListingGate: a launch and at least one listing op. */
export function isListingGate(value: unknown): value is ListingGate {
  return (
    isRecord(value) &&
    Array.isArray(value.launch) &&
    value.launch.length > 0 &&
    value.launch.every((part) => typeof part === 'string') &&
    Array.isArray(value.ops) &&
    value.ops.length > 0 &&
    value.ops.every(isListingOp)
  );
}

/** What the List snapshots Gate runs as root, for its card; runs nothing. */
export async function snapshotListingGate(): Promise<ListingGate> {
  const value = await invoke<unknown>('snapshot_listing_gate');
  if (!isListingGate(value)) {
    throw new Error('snapshot_listing_gate returned a Gate of an unexpected shape');
  }
  return value;
}
