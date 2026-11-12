import { invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  authenticatePinCheck,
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
    authenticatePinCheck(STARTED_AT);
    expect(getPinCheck()).toEqual({ runStartedAt: STARTED_AT, decision: 'authenticated' });
    expect(pinCheckFor(getPinCheck(), STARTED_AT)).toBe('authenticated');
    expect(listCalls()).toBe(1);
    expect(invoke).toHaveBeenCalledTimes(1);
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'skipped', reason: 'helper-missing' });
  });

  it('records skipped for the Run without invoking anything', () => {
    skipPinCheck(STARTED_AT);
    expect(getPinCheck()).toEqual({ runStartedAt: STARTED_AT, decision: 'skipped' });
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
    authenticatePinCheck(STARTED_AT);
    expect(pinCheckFor(getPinCheck(), LATER_RUN)).toBeNull();
  });

  it('resetPinCheck clears the decision', () => {
    skipPinCheck(STARTED_AT);
    resetPinCheck();
    expect(getPinCheck()).toBeNull();
    expect(pinCheckFor(getPinCheck(), STARTED_AT)).toBeNull();
  });

  it('usePinCheck re-renders on a decision and on reset', () => {
    const { result } = renderHook(() => usePinCheck());
    expect(result.current).toBeNull();
    act(() => {
      skipPinCheck(STARTED_AT);
    });
    expect(result.current).toEqual({ runStartedAt: STARTED_AT, decision: 'skipped' });
    act(() => {
      resetPinCheck();
    });
    expect(result.current).toBeNull();
  });
});
