import { useEffect, useState } from 'react';

// A Scan age is shown to the minute at best, so a finer tick would only re-render.
const TICK_MS = 60_000;

/**
 * `Date.now()`, refreshed every `intervalMs`, when the window regains focus and when the
 * page becomes visible again, so a view left idle still ages what it shows. The interval
 * and listeners go with the component.
 */
export function useNow(intervalMs: number = TICK_MS): number {
  const [now, setNow] = useState(Date.now);

  useEffect(() => {
    const tick = () => setNow(Date.now());
    const onVisibilityChange = () => {
      if (document.visibilityState === 'visible') tick();
    };
    const timer = setInterval(tick, intervalMs);
    window.addEventListener('focus', tick);
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => {
      clearInterval(timer);
      window.removeEventListener('focus', tick);
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  }, [intervalMs]);

  return now;
}
