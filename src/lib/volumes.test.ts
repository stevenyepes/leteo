import { invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import { listVolumes, toVolumeOption, type Volume } from './volumes';

const volume: Volume = {
  uuid: '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b',
  fsType: 'ext4',
  encrypted: false,
  sizeBytes: 500_000_000_000,
  usedBytes: 200_000_000_000,
  availBytes: 275_000_000_000,
  mounts: [{ target: '/data', fsroot: '/', subvolume: null, options: ['rw', 'relatime'] }],
  containsHome: false,
};

describe('listVolumes', () => {
  it('calls the list_volumes command', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([volume]);
    await listVolumes();
    expect(invoke).toHaveBeenLastCalledWith('list_volumes');
  });

  it('returns the resolved Volumes unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([volume]);
    await expect(listVolumes()).resolves.toEqual([volume]);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('lsblk exited with status 1');
    await expect(listVolumes()).rejects.toBe('lsblk exited with status 1');
  });
});

describe('toVolumeOption', () => {
  it('maps a Volume to the picker entry, named by its first mount point', () => {
    expect(toVolumeOption(volume)).toEqual({
      id: '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b',
      mountPoint: '/data',
      fsType: 'ext4',
      encrypted: false,
      used: '200 GB',
      free: '275 GB',
    });
  });

  it('carries the encrypted flag through', () => {
    expect(toVolumeOption({ ...volume, encrypted: true }).encrypted).toBe(true);
  });

  it('falls back to an empty mount point when the Volume has no mounts', () => {
    expect(toVolumeOption({ ...volume, mounts: [] }).mountPoint).toBe('');
  });
});
