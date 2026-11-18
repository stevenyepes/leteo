import { invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../lib/settings';
import {
  beginSettingsWrite,
  getSettingsState,
  refreshSettings,
  replaceSettings,
  resetSettings,
  useSettings,
} from './settings';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

function settings(changes: Partial<Settings> = {}): Settings {
  return {
    staleAfterDays: 14,
    agentCheckoutRoots: [],
    scanStaleAfterHours: 24,
    protectedPaths: [],
    excludedPaths: [],
    ignoredVolumes: [],
    disabledDetectors: [],
    ...changes,
  };
}

afterEach(() => {
  act(() => resetSettings());
  if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
  vi.mocked(invoke).mockClear();
});

describe('settings store', () => {
  it('starts idle, with no settings and no detectors', () => {
    expect(getSettingsState()).toEqual({ status: 'idle', settings: null, detectors: [] });
  });

  it('loads the settings and the detectors', async () => {
    const { result } = renderHook(() => useSettings());
    await act(() => refreshSettings());
    expect(result.current.status).toBe('ready');
    expect(result.current.settings).toEqual(settings());
    expect(result.current.detectors.map((detector) => detector.id)).toEqual(['npm-cache', 'trash']);
    expect(result.current.error).toBeUndefined();
  });

  it('is loading while the fetch is in flight', async () => {
    const refresh = refreshSettings();
    expect(getSettingsState().status).toBe('loading');
    await act(() => refresh);
    expect(getSettingsState().status).toBe('ready');
  });

  it('replaces the settings with the ones a write returned', async () => {
    const { result } = renderHook(() => useSettings());
    await act(() => refreshSettings());
    act(() => {
      replaceSettings(settings({ staleAfterDays: 3 }), beginSettingsWrite());
    });
    expect(result.current.status).toBe('ready');
    expect(result.current.settings?.staleAfterDays).toBe(3);
    expect(result.current.detectors).toHaveLength(2);
  });

  it('drops a get_settings answer that lands after a later write', async () => {
    let answer: (value: unknown) => void = () => {};
    vi.mocked(invoke).mockImplementation((cmd, args) =>
      cmd === 'get_settings'
        ? new Promise((resolve) => {
            answer = resolve;
          })
        : Promise.resolve(defaultInvoke?.(cmd, args)),
    );
    const refresh = refreshSettings();
    replaceSettings(settings({ excludedPaths: ['/srv/keep'] }), beginSettingsWrite());
    answer(settings());
    await act(() => refresh);

    const state = getSettingsState();
    expect(state.status).toBe('ready');
    expect(state.settings?.excludedPaths).toEqual(['/srv/keep']);
    // The detectors do not change with a write, so the dropped load still lists them.
    expect(state.detectors).toHaveLength(2);
  });

  it('keeps the newer write when two write replies land in reverse order', async () => {
    const replies: ((value: Settings) => void)[] = [];
    const reply = () =>
      new Promise<Settings>((resolve) => {
        replies.push(resolve);
      });
    async function write(): Promise<boolean> {
      const seq = beginSettingsWrite();
      return replaceSettings(await reply(), seq);
    }
    const older = write();
    const newer = write();
    replies[1]?.(settings({ disabledDetectors: ['trash'] }));
    expect(await act(() => newer)).toBe(true);
    replies[0]?.(settings({ excludedPaths: ['/srv/keep'] }));
    expect(await act(() => older)).toBe(false);

    const state = getSettingsState();
    expect(state.status).toBe('ready');
    expect(state.settings).toEqual(settings({ disabledDetectors: ['trash'] }));
  });

  it('drops a get_settings answer that lands after a later refresh', async () => {
    const answers: ((value: unknown) => void)[] = [];
    vi.mocked(invoke).mockImplementation((cmd, args) =>
      cmd === 'get_settings'
        ? new Promise((resolve) => {
            answers.push(resolve);
          })
        : Promise.resolve(defaultInvoke?.(cmd, args)),
    );
    const first = refreshSettings();
    const second = refreshSettings();
    answers[1]?.(settings({ staleAfterDays: 7 }));
    await act(() => second);
    answers[0]?.(settings({ staleAfterDays: 30 }));
    await act(() => first);
    expect(getSettingsState().settings?.staleAfterDays).toBe(7);
  });

  it('sets the error state and logs when get_settings fails', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await act(() => refreshSettings());
    vi.mocked(invoke).mockImplementation((cmd, args) =>
      cmd === 'get_settings'
        ? Promise.reject('cannot read settings.json')
        : Promise.resolve(defaultInvoke?.(cmd, args)),
    );
    await act(() => refreshSettings());

    const state = getSettingsState();
    expect(state.status).toBe('error');
    expect(state.error).toBe('cannot read settings.json');
    // The last good copy is kept, so a reader is not left without one.
    expect(state.settings).toEqual(settings());
    expect(error).toHaveBeenCalledWith(
      '[leteo] could not load the settings:',
      'cannot read settings.json',
    );
    error.mockRestore();
  });

  it('sets the error state when list_detectors fails', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    vi.mocked(invoke).mockImplementation((cmd, args) =>
      cmd === 'list_detectors'
        ? Promise.reject(new Error('no detectors'))
        : Promise.resolve(defaultInvoke?.(cmd, args)),
    );
    await act(() => refreshSettings());

    const state = getSettingsState();
    expect(state.status).toBe('error');
    expect(state.error).toBe('Error: no detectors');
    expect(state.settings).toEqual(settings());
    expect(state.detectors).toEqual([]);
    error.mockRestore();
  });

  it('is emptied by resetSettings, which drops a load still in flight', async () => {
    const refresh = refreshSettings();
    resetSettings();
    await act(() => refresh);
    expect(getSettingsState()).toEqual({ status: 'idle', settings: null, detectors: [] });
  });
});
