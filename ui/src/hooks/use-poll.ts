import { useCallback, useEffect, useRef, useState } from "react";

export const DEFAULT_POLL_MS = 5000;

export interface PollState<T> {
  data: T | undefined;
  error: unknown;
  loading: boolean;
  updatedAt: number | undefined;
  refresh: () => void;
}

/**
 * Fetches immediately and then every `intervalMs` while the tab is visible.
 * `key` identifies the request: when it changes, in-flight work is aborted and
 * a fresh fetch starts. Pass `intervalMs = 0` to fetch once.
 */
export function usePoll<T>(
  key: string | null,
  fetcher: (signal: AbortSignal) => Promise<T>,
  intervalMs: number = DEFAULT_POLL_MS,
): PollState<T> {
  const [data, setData] = useState<T | undefined>(undefined);
  const [error, setError] = useState<unknown>(undefined);
  const [loading, setLoading] = useState(key !== null);
  const [updatedAt, setUpdatedAt] = useState<number | undefined>(undefined);
  const [tick, setTick] = useState(0);
  const fetcherRef = useRef(fetcher);
  fetcherRef.current = fetcher;
  const lastKey = useRef(key);

  useEffect(() => {
    if (key === null) {
      setLoading(false);
      return;
    }
    if (lastKey.current !== key) {
      lastKey.current = key;
      setData(undefined);
    }
    let controller: AbortController | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let stopped = false;

    const run = async () => {
      controller?.abort();
      controller = new AbortController();
      const signal = controller.signal;
      setLoading(true);
      try {
        const result = await fetcherRef.current(signal);
        if (signal.aborted || stopped) return;
        setData(result);
        setError(undefined);
        setUpdatedAt(Date.now());
      } catch (err) {
        if (signal.aborted || stopped) return;
        setError(err);
      } finally {
        if (!signal.aborted && !stopped) setLoading(false);
      }
      schedule();
    };

    const schedule = () => {
      if (stopped || intervalMs <= 0) return;
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (typeof document !== "undefined" && document.hidden) {
          schedule();
          return;
        }
        void run();
      }, intervalMs);
    };

    const onVisible = () => {
      if (!document.hidden) void run();
    };

    void run();
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      stopped = true;
      clearTimeout(timer);
      controller?.abort();
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [key, intervalMs, tick]);

  const refresh = useCallback(() => setTick((t) => t + 1), []);
  return { data, error, loading, updatedAt, refresh };
}

/** Re-renders every `intervalMs` so relative timestamps stay current. */
export function useNow(intervalMs = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), intervalMs);
    return () => clearInterval(id);
  }, [intervalMs]);
  return now;
}
