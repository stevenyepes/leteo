import { invoke } from '@tauri-apps/api/core';
import type { VolumeOption } from '../components/VolumePicker';
import { formatBytes } from './format';

/** One place a Volume is mounted. */
export interface VolumeMount {
  target: string;
  fsroot: string;
  /** btrfs subvolume path; `null` on non-btrfs. */
  subvolume: string | null;
  options: string[];
}

/**
 * One mounted filesystem, as `list_volumes` reports it.
 * Sizes are bytes; u64 on the Rust side, exact in a JS number below 2^53 (~9 PB).
 */
export interface Volume {
  uuid: string;
  fsType: string;
  encrypted: boolean;
  sizeBytes: number;
  usedBytes: number;
  availBytes: number;
  /** In findmnt order, never empty. */
  mounts: VolumeMount[];
  containsHome: boolean;
}

export async function listVolumes(): Promise<Volume[]> {
  return invoke<Volume[]>('list_volumes');
}

/** A detected Volume as the picker draws it, named by its first mount point. */
export function toVolumeOption(v: Volume): VolumeOption {
  return {
    id: v.uuid,
    mountPoint: v.mounts[0]?.target ?? '',
    fsType: v.fsType,
    encrypted: v.encrypted,
    used: formatBytes(v.usedBytes),
    free: formatBytes(v.availBytes),
  };
}

/** Whether an Item fits on a {@link MoveTarget}, as core's `MoveFit` reports it. */
export type MoveFit =
  /** It fits, leaving this much free after the move and its headroom. */
  | { kind: 'fits'; leftAfterBytes: number }
  /** It doesn't fit: this much more space is needed. */
  | { kind: 'short'; shortBytes: number }
  /** The filesystem cannot hold a file this large (`vfat` over 4 GiB − 1). */
  | { kind: 'too-large-for-fs' };

/** One Volume an Item could be moved to, as `move_targets` reports it (D265, D266). */
export interface MoveTarget {
  uuid: string;
  /** The Volume's first mount target, the folder the picker pre-fills. */
  mountPoint: string;
  fsType: string;
  availBytes: number;
  fit: MoveFit;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isFiniteNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

function isMoveFit(value: unknown): value is MoveFit {
  if (!isRecord(value)) return false;
  switch (value.kind) {
    case 'fits':
      return isFiniteNumber(value.leftAfterBytes);
    case 'short':
      return isFiniteNumber(value.shortBytes);
    case 'too-large-for-fs':
      return true;
    default:
      return false;
  }
}

/** Whether `value` has the shape of a MoveTarget in every field. */
export function isMoveTarget(value: unknown): value is MoveTarget {
  return (
    isRecord(value) &&
    typeof value.uuid === 'string' &&
    typeof value.mountPoint === 'string' &&
    typeof value.fsType === 'string' &&
    isFiniteNumber(value.availBytes) &&
    isMoveFit(value.fit)
  );
}

/**
 * The Volumes the Item at `path` in the last Scan could be moved to, each with whether
 * it fits there. The backend rules eligibility and fit; this only checks the shape.
 */
export async function moveTargets(path: string): Promise<MoveTarget[]> {
  const value = await invoke<unknown>('move_targets', { path });
  if (!Array.isArray(value) || !value.every(isMoveTarget)) {
    throw new Error('move_targets returned targets of an unexpected shape');
  }
  return value;
}
