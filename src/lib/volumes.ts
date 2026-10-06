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
