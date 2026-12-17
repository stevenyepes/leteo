import '@testing-library/jest-dom/vitest';
import { cleanup } from '@testing-library/react';
import { afterEach, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({
  /** Stands in for the IPC channel: it only holds the handler the wrapper sets. */
  Channel: class Channel<T> {
    id = 0;
    onmessage: (response: T) => void = () => {};
  },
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
      // One target that fits and one short, whatever `path` is sent.
      case 'move_targets':
        return [
          {
            uuid: '5d1e7c2a-3b4f-4a6e-8d9c-0e1f2a3b4c5d',
            mountPoint: '/mnt/archive',
            fsType: 'ext4',
            availBytes: 400_000_000_000,
            fit: { kind: 'fits', leftAfterBytes: 339_932_891_136 },
          },
          {
            uuid: '1A2B-3C4D',
            mountPoint: '/boot',
            fsType: 'vfat',
            availBytes: 916_455_424,
            fit: { kind: 'short', shortBytes: 59_150_653_440 },
          },
        ];
      case 'start_scan':
        return { outcome: 'cancelled' };
      case 'cancel_scan':
        return false;
      case 'rescan_category':
        return { outcome: 'cancelled' };
      // The Run commands answer the same whatever `selection` and `moves` they are sent.
      case 'build_plan':
        return { steps: [], fingerprint: '0000000000000000' };
      case 'preflight':
        return [];
      case 'start_run':
        return {
          steps: [],
          reconciliation: {
            deletedBytes: 0,
            availBeforeBytes: null,
            availAfterBytes: null,
            gainedBytes: null,
            notYetReturnedBytes: null,
            measuredAt: 0,
            mayStillBeSettling: false,
            mayBeCompressed: false,
          },
        };
      case 'stop_run':
        return false;
      case 'answer_gate':
        return true;
      case 'list_runs':
        return [];
      case 'list_privileged_actions':
        return [];
      case 'get_settings':
        return {
          staleAfterDays: 14,
          agentCheckoutRoots: [],
          scanStaleAfterHours: 24,
          protectedPaths: [],
          excludedPaths: [],
          ignoredVolumes: [],
          disabledDetectors: [],
        };
      case 'add_excluded_path':
      case 'remove_excluded_path':
      case 'add_agent_checkout_root':
      case 'remove_agent_checkout_root':
      case 'set_volume_ignored':
      case 'set_detector_enabled':
      case 'set_stale_after_days':
      case 'set_scan_stale_after_hours':
        // The default Settings, unchanged; a test that needs the change mocks it.
        return {
          staleAfterDays: 14,
          agentCheckoutRoots: [],
          scanStaleAfterHours: 24,
          protectedPaths: [],
          excludedPaths: [],
          ignoredVolumes: [],
          disabledDetectors: [],
        };
      case 'list_detectors':
        return [
          {
            id: 'npm-cache',
            label: 'npm cache',
            category: 'package-caches',
            safety: 'regenerates',
          },
          { id: 'trash', label: 'Trash', category: 'system-apps', safety: 'your-call' },
        ];
      case 'list_snapshots':
        // Nothing listed by default; a test that needs a listing mocks it.
        return { state: 'skipped', reason: 'helper-missing' };
      case 'snapshot_listing_gate':
        // What Rust's `listing_gate()` returns; a test that needs another launch mocks it.
        return {
          launch: ['/usr/bin/pkexec', '--disable-internal-agent', '/usr/lib/leteo/leteo-helper'],
          ops: [{ op: 'snapshot-list' }, { op: 'qgroup-show' }],
        };
      case 'load_cached_scan':
        // No cached Scan by default.
        return null;
      case 'load_remembered_choices':
        // No remembered choices by default.
        return [];
      case 'save_remembered_choices':
      case 'forget_remembered_choices':
        return null;
      case 'steam_installed':
        return true;
      default:
        throw new Error(`unmocked Tauri command: ${cmd}`);
    }
  }),
}));

// Opens nothing; a test that needs a failure mocks it.
vi.mock('@tauri-apps/plugin-opener', () => ({ openUrl: vi.fn(async () => {}) }));

afterEach(() => {
  cleanup();
});
