import { invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import {
  isMoveTarget,
  listVolumes,
  type MoveTarget,
  moveTargets,
  toVolumeOption,
  type Volume,
} from './volumes';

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

const fitting: MoveTarget = {
  uuid: '1A2B-3C4D',
  mountPoint: '/mnt/usb',
  fsType: 'ext4',
  availBytes: 64_000_000_000,
  fit: { kind: 'fits', leftAfterBytes: 50_000_000_000 },
};

describe('moveTargets', () => {
  it('calls the move_targets command with the Item path', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([fitting]);
    await moveTargets('/home/u/vm/win.qcow2');
    expect(invoke).toHaveBeenLastCalledWith('move_targets', { path: '/home/u/vm/win.qcow2' });
  });

  it('returns the targets of the setup mock: one that fits and one short', async () => {
    const targets = await moveTargets('/home/u/vm/win.qcow2');
    expect(targets.map((t) => t.fit.kind)).toEqual(['fits', 'short']);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('no Scan has run yet');
    await expect(moveTargets('/x')).rejects.toBe('no Scan has run yet');
  });

  it.each([
    ['null', null],
    ['an object', fitting],
    ['an entry of an unexpected shape', [fitting, { uuid: 'x' }]],
  ])('throws on %s', async (_, value) => {
    vi.mocked(invoke).mockResolvedValueOnce(value);
    await expect(moveTargets('/x')).rejects.toThrow();
  });
});

describe('isMoveTarget', () => {
  it.each([
    ['one that fits', fitting],
    ['one short', { ...fitting, fit: { kind: 'short', shortBytes: 1 } }],
    [
      'one too large for its filesystem',
      { ...fitting, fsType: 'vfat', fit: { kind: 'too-large-for-fs' } },
    ],
  ])('accepts %s', (_, value) => {
    expect(isMoveTarget(value)).toBe(true);
  });

  it.each([
    ['null', null],
    ['a missing uuid', { ...fitting, uuid: undefined }],
    ['a non-string mount point', { ...fitting, mountPoint: 1 }],
    ['a missing fsType', { ...fitting, fsType: undefined }],
    ['a non-finite availBytes', { ...fitting, availBytes: Number.NaN }],
    ['a missing fit', { ...fitting, fit: undefined }],
    ['an unknown fit kind', { ...fitting, fit: { kind: 'maybe' } }],
    ['a fit without leftAfterBytes', { ...fitting, fit: { kind: 'fits' } }],
    ['a short without shortBytes', { ...fitting, fit: { kind: 'short' } }],
  ])('rejects %s', (_, value) => {
    expect(isMoveTarget(value)).toBe(false);
  });
});
