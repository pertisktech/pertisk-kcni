import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { api } from "@/lib/api";
import type { SessionResponse } from "@/lib/api-types";

interface SessionContextValue {
  /** undefined while the first /session request is in flight. */
  session: SessionResponse | undefined;
  error: unknown;
  refresh: () => Promise<SessionResponse | undefined>;
  logout: () => Promise<void>;
}

const SessionContext = createContext<SessionContextValue>({
  session: undefined,
  error: undefined,
  refresh: async () => undefined,
  logout: async () => {},
});

export function SessionProvider({ children }: { children: ReactNode }) {
  const [session, setSession] = useState<SessionResponse | undefined>(undefined);
  const [error, setError] = useState<unknown>(undefined);

  const refresh = useCallback(async () => {
    try {
      const next = await api.session();
      setSession(next);
      setError(undefined);
      return next;
    } catch (err) {
      setError(err);
      return undefined;
    }
  }, []);

  const logout = useCallback(async () => {
    try {
      await api.logout();
    } finally {
      await refresh();
    }
  }, [refresh]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const value = useMemo(
    () => ({ session, error, refresh, logout }),
    [session, error, refresh, logout],
  );
  return <SessionContext.Provider value={value}>{children}</SessionContext.Provider>;
}

// eslint-disable-next-line react-refresh/only-export-components -- context hook
export function useSession() {
  return useContext(SessionContext);
}

/** True when the relay requires a password and this browser has no session. */
// eslint-disable-next-line react-refresh/only-export-components -- pure helper
export function needsLogin(session: SessionResponse | undefined): boolean {
  return Boolean(session && session.auth_mode !== "none" && !session.authenticated);
}
