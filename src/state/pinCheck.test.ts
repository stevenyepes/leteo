import { invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  authenticatePinCheck,
  clearPinCheck,
  getPinCheck,
  pinCheckFor,
  resetPinCheck,
  skipPinCheck,
  usePinCheck,
} from './pinCheck';
import { getSnapshots, resetSnapshots } from './snapshots';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

const STARTED_AT = 1_700_000_000_000;
const LATER_RUN = 1_700_000_600_000;
const VOLUME_ID = '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b';

function listCalls(): number {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'list_snapshots').length;
}

/** Lets settled promises run their handlers. */
async function flush(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
  vi.mocked(invoke).mockClear();
});

afterEach(() => {
  act(() => {
    resetPinCheck();
    resetSnapshots();
  });
  if (defaultInvoke) {
    vi.mocked(invoke).mockImplementation(defaultInvoke);
  }
});

describe('pin-check decision', () => {
  it('starts with no decision and lists nothing on its own', () => {
    expect(getPinCheck()).toBeNull();
    expect(pinCheckFor(getPinCheck(), STARTED_AT)).toBeNull();
    expect(invoke).not.toHaveBeenCalled();
  });

  it('records authenticated for the Run and lists the snapshots exactly once', async () => {
    authenticatePinCheck(STARTED_AT, VOLUME_ID);
    expect(getPinCheck()).toEqual({ run: STARTED_AT, decision: 'authenticated' });
    expect(pinCheckFor(getPinCheck(), STARTED_AT)).toBe('authenticated');
    expect(listCalls()).toBe(1);
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith('list_snapshots', { volumeId: VOLUME_ID });
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'skipped', reason: 'helper-missing' });
  });

  it('records skipped for the Run without invoking anything', () => {
    skipPinCheck(STARTED_AT);
    expect(getPinCheck()).toEqual({ run: STARTED_AT, decision: 'skipped' });
    expect(pinCheckFor(getPinCheck(), STARTED_AT)).toBe('skipped');
    expect(invoke).not.toHaveBeenCalled();
    expect(getSnapshots()).toEqual({ phase: 'idle' });
  });

  it('does not carry a decision over to a Run with another startedAt', () => {
    skipPinCheck(STARTED_AT);
    expect(pinCheckFor(getPinCheck(), LATER_RUN)).toBeNull();
    act(() => {
      resetPinCheck();
    });
    authenticatePinCheck(STARTED_AT, VOLUME_ID);
    expect(pinCheckFor(getPinCheck(), LATER_RUN)).toBeNull();
  });

  it('resetPinCheck clears the decision', () => {
    skipPinCheck(STARTED_AT);
    resetPinCheck();
    expect(getPinCheck()).toBeNull();
    expect(pinCheckFor(getPinCheck(), STARTED_AT)).toBeNull();
  });

  it('keys a History record by its id, apart from a finished Run', () => {
    skipPinCheck('1700000000-42-0');
    expect(pinCheckFor(getPinCheck(), '1700000000-42-0')).toBe('skipped');
    expect(pinCheckFor(getPinCheck(), STARTED_AT)).toBeNull();
  });

  it("clearPinCheck forgets only that Run's decision", () => {
    skipPinCheck(STARTED_AT);
    clearPinCheck(LATER_RUN);
    expect(pinCheckFor(getPinCheck(), STARTED_AT)).toBe('skipped');
    clearPinCheck(STARTED_AT);
    expect(getPinCheck()).toBeNull();
  });

  it('usePinCheck re-renders on a decision and on reset', () => {
    const { result } = renderHook(() => usePinCheck());
    expect(result.current).toBeNull();
    act(() => {
      skipPinCheck(STARTED_AT);
    });
    expect(result.current).toEqual({ run: STARTED_AT, decision: 'skipped' });
    act(() => {
      resetPinCheck();
    });
    expect(result.current).toBeNull();
  });
});
