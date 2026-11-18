import { act, fireEvent, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useNow } from './now';

const START_MS = 1_800_000_000_000;
const MINUTE_MS = 60_000;

function setVisibility(state: DocumentVisibilityState) {
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(state);
  fireEvent(document, new Event('visibilitychange'));
}

describe('useNow', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it('returns the time at mount and ticks once a minute by default', () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(START_MS);
    const { result } = renderHook(() => useNow());
    expect(result.current).toBe(START_MS);
    act(() => vi.advanceTimersByTime(MINUTE_MS - 1));
    expect(result.current).toBe(START_MS);
    act(() => vi.advanceTimersByTime(1));
    expect(result.current).toBe(START_MS + MINUTE_MS);
  });

  it('ticks at the given interval', () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(START_MS);
    const { result } = renderHook(() => useNow(1_000));
    act(() => vi.advanceTimersByTime(1_000));
    expect(result.current).toBe(START_MS + 1_000);
  });

  it('refreshes on window focus', () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(START_MS);
    const { result } = renderHook(() => useNow());
    vi.setSystemTime(START_MS + 5 * MINUTE_MS);
    expect(result.current).toBe(START_MS);
    fireEvent.focus(window);
    expect(result.current).toBe(START_MS + 5 * MINUTE_MS);
  });

  it('refreshes when the page becomes visible, not when it is hidden', () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(START_MS);
    const { result } = renderHook(() => useNow());
    vi.setSystemTime(START_MS + 5 * MINUTE_MS);
    setVisibility('hidden');
    expect(result.current).toBe(START_MS);
    setVisibility('visible');
    expect(result.current).toBe(START_MS + 5 * MINUTE_MS);
  });

  it('removes its interval and listeners on unmount', () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(START_MS);
    const removeWindow = vi.spyOn(window, 'removeEventListener');
    const removeDocument = vi.spyOn(document, 'removeEventListener');
    const { unmount } = renderHook(() => useNow());
    expect(vi.getTimerCount()).toBe(1);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
    expect(removeWindow).toHaveBeenCalledWith('focus', expect.any(Function));
    expect(removeDocument).toHaveBeenCalledWith('visibilitychange', expect.any(Function));
  });
});
