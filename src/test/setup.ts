import '@testing-library/jest-dom/vitest';
import { cleanup } from '@testing-library/react';
import { afterEach, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async (cmd: string): Promise<unknown> => {
    switch (cmd) {
      case 'get_app_info':
        return { version: '0.0.0-test' };
      case 'list_volumes':
        // The home Volume is second, so tests can tell "default to home" from "default to first".
        return [
          {
            uuid: '1A2B-3C4D',
            fsType: 'vfat',
            encrypted: false,
            sizeBytes: 1_073_741_824,
            usedBytes: 157_286_400,
            availBytes: 916_455_424,
            mounts: [
              { target: '/boot', fsroot: '/', subvolume: null, options: ['rw', 'relatime'] },
            ],
            containsHome: false,
          },
          {
            uuid: '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a',
            fsType: 'btrfs',
            encrypted: true,
            sizeBytes: 1_900_000_000_000,
            usedBytes: 812_000_000_000,
            availBytes: 1_080_000_000_000,
            mounts: [
              {
                target: '/',
                fsroot: '/@',
                subvolume: '/@',
                options: ['rw', 'noatime', 'subvol=/@'],
              },
              {
                target: '/home',
                fsroot: '/@home',
                subvolume: '/@home',
                options: ['rw', 'noatime', 'subvol=/@home'],
              },
            ],
            containsHome: true,
          },
        ];
      default:
        throw new Error(`unmocked Tauri command: ${cmd}`);
    }
  }),
}));

afterEach(() => {
  cleanup();
});
