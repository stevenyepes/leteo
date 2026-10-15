import { invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import {
  addAgentCheckoutRoot,
  addExcludedPath,
  addProtectedPath,
  type DetectorInfo,
  getSettings,
  isDetectorInfo,
  isSettings,
  listDetectors,
  protectingEntry,
  removeAgentCheckoutRoot,
  removeExcludedPath,
  removeProtectedPath,
  type Settings,
  setDetectorEnabled,
  setScanStaleAfterHours,
  setStaleAfterDays,
  setVolumeIgnored,
  validateAgentCheckoutRoot,
  validateExcludedPath,
  validateProtectedPath,
  validateScanStaleAfterHours,
  validateStaleAfterDays,
} from './settings';

const settings: Settings = {
  staleAfterDays: 14,
  agentCheckoutRoots: ['~/Projects/Agentic/projects/*/repos/*'],
  scanStaleAfterHours: 24,
  protectedPaths: ['/home/u/work'],
  excludedPaths: ['/home/u/vm'],
  ignoredVolumes: ['1A2B-3C4D'],
  disabledDetectors: ['trash'],
};

describe('getSettings', () => {
  it('calls the get_settings command and returns the Settings', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(settings);
    await expect(getSettings()).resolves.toEqual(settings);
    expect(invoke).toHaveBeenLastCalledWith('get_settings');
  });

  it('throws on a payload of an unexpected shape', async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ staleAfterDays: 14 });
    await expect(getSettings()).rejects.toThrow();
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('settings.json is corrupt');
    await expect(getSettings()).rejects.toBe('settings.json is corrupt');
  });
});

describe('addProtectedPath', () => {
  it('calls add_protected_path with the path and returns the new Settings', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(settings);
    await expect(addProtectedPath('/home/u/work')).resolves.toEqual(settings);
    expect(invoke).toHaveBeenLastCalledWith('add_protected_path', { path: '/home/u/work' });
  });

  it('throws on a payload of an unexpected shape', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(null);
    await expect(addProtectedPath('/home/u/work')).rejects.toThrow();
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('/home/u/work does not exist');
    await expect(addProtectedPath('/home/u/work')).rejects.toBe('/home/u/work does not exist');
  });
});

describe('removeProtectedPath', () => {
  it('calls remove_protected_path with the path and returns the new Settings', async () => {
    const after = { ...settings, protectedPaths: [] };
    vi.mocked(invoke).mockResolvedValueOnce(after);
    await expect(removeProtectedPath('/home/u/work')).resolves.toEqual(after);
    expect(invoke).toHaveBeenLastCalledWith('remove_protected_path', { path: '/home/u/work' });
  });

  it('throws on a payload of an unexpected shape', async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ ...settings, protectedPaths: [7] });
    await expect(removeProtectedPath('/home/u/work')).rejects.toThrow();
  });
});

describe('isSettings', () => {
  it('accepts well-formed Settings', () => {
    expect(isSettings(settings)).toBe(true);
    expect(isSettings({ ...settings, protectedPaths: [] })).toBe(true);
  });

  it.each([
    ['null', null],
    ['an array', [settings]],
    ['a missing protectedPaths', { ...settings, protectedPaths: undefined }],
    ['a non-string protected path', { ...settings, protectedPaths: [1] }],
    ['a non-array agentCheckoutRoots', { ...settings, agentCheckoutRoots: 'x' }],
    ['a string staleAfterDays', { ...settings, staleAfterDays: '14' }],
    ['a non-finite scanStaleAfterHours', { ...settings, scanStaleAfterHours: Number.NaN }],
    ['a missing excludedPaths', { ...settings, excludedPaths: undefined }],
    ['a missing ignoredVolumes', { ...settings, ignoredVolumes: undefined }],
    ['a missing disabledDetectors', { ...settings, disabledDetectors: undefined }],
    ['a non-string excluded path', { ...settings, excludedPaths: [1] }],
    ['a non-array ignoredVolumes', { ...settings, ignoredVolumes: '1A2B-3C4D' }],
    ['a non-string disabled detector', { ...settings, disabledDetectors: [null] }],
  ])('rejects %s', (_, value) => {
    expect(isSettings(value)).toBe(false);
  });
});

describe.each<[string, () => Promise<Settings>, string, Record<string, unknown>]>([
  [
    'addExcludedPath',
    () => addExcludedPath('/home/u/vm'),
    'add_excluded_path',
    { path: '/home/u/vm' },
  ],
  [
    'removeExcludedPath',
    () => removeExcludedPath('/home/u/vm'),
    'remove_excluded_path',
    { path: '/home/u/vm' },
  ],
  [
    'addAgentCheckoutRoot',
    () => addAgentCheckoutRoot('~/agents/*'),
    'add_agent_checkout_root',
    { root: '~/agents/*' },
  ],
  [
    'removeAgentCheckoutRoot',
    () => removeAgentCheckoutRoot('~/agents/*'),
    'remove_agent_checkout_root',
    { root: '~/agents/*' },
  ],
  [
    'setVolumeIgnored',
    () => setVolumeIgnored('1A2B-3C4D', true),
    'set_volume_ignored',
    { uuid: '1A2B-3C4D', ignored: true },
  ],
  [
    'setDetectorEnabled',
    () => setDetectorEnabled('trash', false),
    'set_detector_enabled',
    { id: 'trash', enabled: false },
  ],
  ['setStaleAfterDays', () => setStaleAfterDays(7), 'set_stale_after_days', { days: 7 }],
  [
    'setScanStaleAfterHours',
    () => setScanStaleAfterHours(48),
    'set_scan_stale_after_hours',
    { hours: 48 },
  ],
])('%s', (_, call, command, args) => {
  it(`calls ${command} with its arguments and returns the new Settings`, async () => {
    vi.mocked(invoke).mockResolvedValueOnce(settings);
    await expect(call()).resolves.toEqual(settings);
    expect(invoke).toHaveBeenLastCalledWith(command, args);
  });

  it('throws on a payload of an unexpected shape', async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ ...settings, excludedPaths: undefined });
    await expect(call()).rejects.toThrow();
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('settings.json is corrupt');
    await expect(call()).rejects.toBe('settings.json is corrupt');
  });
});

describe('listDetectors', () => {
  const detectors: DetectorInfo[] = [
    { id: 'npm-cache', label: 'npm cache', category: 'package-caches', safety: 'regenerates' },
    { id: 'trash', label: 'Trash', category: 'system-apps', safety: 'your-call' },
  ];

  it('calls list_detectors with no arguments and returns the detectors', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(detectors);
    await expect(listDetectors()).resolves.toEqual(detectors);
    expect(invoke).toHaveBeenLastCalledWith('list_detectors');
  });

  it.each([
    ['null', null],
    ['an object', detectors[0]],
    ['an entry of an unexpected shape', [...detectors, { id: 'x' }]],
  ])('throws on %s', async (_, value) => {
    vi.mocked(invoke).mockResolvedValueOnce(value);
    await expect(listDetectors()).rejects.toThrow();
  });

  it('accepts a well-formed DetectorInfo', () => {
    expect(isDetectorInfo(detectors[0])).toBe(true);
  });

  it.each([
    ['null', null],
    ['a missing id', { ...detectors[0], id: undefined }],
    ['a non-string label', { ...detectors[0], label: 1 }],
    ['a missing category', { ...detectors[0], category: undefined }],
    ['an unknown safety', { ...detectors[0], safety: 'safe' }],
    ['a missing safety', { ...detectors[0], safety: undefined }],
  ])('rejects %s', (_, value) => {
    expect(isDetectorInfo(value)).toBe(false);
  });
});

// The copy below is the core `Display` of `ExcludedPathError`, `AgentRootError` and
// `ThresholdError`, word for word.
describe('validateExcludedPath', () => {
  const existing = ['/home/u/vm'];

  it.each([
    ['', 'type a path'],
    ['   ', 'type a path'],
    ['vm', 'type an absolute path'],
    ['~/vm', 'type an absolute path'],
    ['/a/../b', 'an excluded path cannot contain ..'],
    ['/a/..', 'an excluded path cannot contain ..'],
    ['/', 'excluding / would skip the whole Volume'],
    [' //./ ', 'excluding / would skip the whole Volume'],
    ['/home/u/vm/', '/home/u/vm is already excluded'],
    [' /home/u//vm/./ ', '/home/u/vm is already excluded'],
  ])('refuses %j', (input, message) => {
    expect(validateExcludedPath(input, existing)).toBe(message);
  });

  it.each(['/home/u/vms', '/home/u', '/home/u/vm/x', '/a/..b', '/does/not/exist'])(
    'accepts %j',
    (input) => {
      expect(validateExcludedPath(input, existing)).toBeNull();
    },
  );
});

describe('validateAgentCheckoutRoot', () => {
  const existing = ['~/Projects/Agentic/projects/*/repos/*', '/srv/agents//*/'];

  it.each([
    ['', 'type a path'],
    ['  ', 'type a path'],
    ['agents/*', 'type a path starting with / or ~/'],
    ['~', 'type a path starting with / or ~/'],
    ['~agents', 'type a path starting with / or ~/'],
    ['/a/../b', 'an agent checkout root cannot contain ..'],
    ['~/a/..', 'an agent checkout root cannot contain ..'],
    ['/srv/foo*', '* must be a whole path component'],
    ['~/a/**/b', '* must be a whole path component'],
    ['/', 'a checkout root must name a folder below / or ~'],
    [' //. ', 'a checkout root must name a folder below / or ~'],
    ['~/', 'a checkout root must name a folder below / or ~'],
    ['~/./', 'a checkout root must name a folder below / or ~'],
    [
      '~/Projects/Agentic/projects/*/repos/*/',
      '~/Projects/Agentic/projects/*/repos/* is already listed',
    ],
    [' /srv/agents/./* ', '/srv/agents/* is already listed'],
  ])('refuses %j', (input, message) => {
    expect(validateAgentCheckoutRoot(input, existing)).toBe(message);
  });

  it.each(['~/agents', '~/agents/*/repos/*', '/srv/agents/*/x', '/srv/a..b'])(
    'accepts %j',
    (input) => {
      expect(validateAgentCheckoutRoot(input, existing)).toBeNull();
    },
  );

  it('accepts the default root once it is removed', () => {
    expect(validateAgentCheckoutRoot('~/Projects/Agentic/projects/*/repos/*', [])).toBeNull();
  });

  it('names the root as core stores it, so ~/work/ reads as ~/work', () => {
    expect(validateAgentCheckoutRoot('~/work/', ['~/work'])).toBe('~/work is already listed');
  });
});

describe('validateStaleAfterDays', () => {
  it.each([0, -1, 3651, 1.5, Number.NaN, Number.POSITIVE_INFINITY])('refuses %d', (days) => {
    expect(validateStaleAfterDays(days)).toBe('type a number of days from 1 to 3650');
  });

  it.each([1, 14, 3650])('accepts %d', (days) => {
    expect(validateStaleAfterDays(days)).toBeNull();
  });
});

describe('validateScanStaleAfterHours', () => {
  it.each([0, -1, 8761, 0.5, Number.NaN])('refuses %d', (hours) => {
    expect(validateScanStaleAfterHours(hours)).toBe('type a number of hours from 1 to 8760');
  });

  it.each([1, 24, 8760])('accepts %d', (hours) => {
    expect(validateScanStaleAfterHours(hours)).toBeNull();
  });
});

describe('validateProtectedPath', () => {
  const existing = ['/home/u/work'];

  it.each([
    ['', 'Type a path'],
    ['   ', 'Type a path'],
    ['work/x', 'Type an absolute path'],
    ['~/x', 'Type an absolute path'],
    ['/a/../b', 'A protected path cannot contain ..'],
    ['/a/..', 'A protected path cannot contain ..'],
    ['/home/u/work/', '/home/u/work is already protected'],
    [' /home/u//work/./ ', '/home/u/work is already protected'],
  ])('refuses %j', (input, message) => {
    expect(validateProtectedPath(input, existing)).toBe(message);
  });

  it.each(['/home/u/work2', '/home/u/workbench', '/a/..b', '/srv/data'])('accepts %j', (input) => {
    expect(validateProtectedPath(input, existing)).toBeNull();
  });

  it('accepts a path when nothing is protected yet', () => {
    expect(validateProtectedPath('/home/u/work', [])).toBeNull();
  });
});

describe('protectingEntry', () => {
  const entries = ['/srv/data', '/home/u/work'];

  it('returns the entry a path equals', () => {
    expect(protectingEntry('/home/u/work', entries)).toBe('/home/u/work');
  });

  it('returns the entry a path lies under', () => {
    expect(protectingEntry('/home/u/work/x/y', entries)).toBe('/home/u/work');
  });

  it('returns the entry a path holds', () => {
    expect(protectingEntry('/home/u', entries)).toBe('/home/u/work');
    expect(protectingEntry('/', entries)).toBe('/srv/data');
  });

  it('compares whole components, never string prefixes', () => {
    expect(protectingEntry('/home/u/workbench', entries)).toBeNull();
    expect(protectingEntry('/home/u/workbench/x', entries)).toBeNull();
    expect(protectingEntry('/home/u/wor', entries)).toBeNull();
    expect(protectingEntry('/home/v', entries)).toBeNull();
  });

  it('ignores a trailing or repeated slash', () => {
    expect(protectingEntry('/home/u//work/', entries)).toBe('/home/u/work');
  });

  it('returns null for an empty list', () => {
    expect(protectingEntry('/home/u/work', [])).toBeNull();
  });
});
