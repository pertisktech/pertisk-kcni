import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";
import { site } from "@/config/site";

// eslint-disable-next-line react-refresh/only-export-components -- shared option list
export const windowOptions = [
  { value: 300, label: "Last 5 min" },
  { value: 900, label: "Last 15 min" },
] as const;

export type WindowSeconds = (typeof windowOptions)[number]["value"];

export interface Scope {
  /** Selected namespace, or "" for all namespaces. */
  namespace: string;
  windowS: WindowSeconds;
}

interface ScopeContextValue extends Scope {
  setNamespace: (namespace: string) => void;
  setWindowS: (windowS: WindowSeconds) => void;
  namespaces: string[];
  setNamespaces: (namespaces: string[]) => void;
}

const defaultScope: Scope = { namespace: "", windowS: 900 };

function readScope(): Scope {
  try {
    const raw = localStorage.getItem(site.scopeKey);
    if (!raw) return defaultScope;
    const parsed = JSON.parse(raw) as Partial<Scope>;
    return {
      namespace: typeof parsed.namespace === "string" ? parsed.namespace : "",
      windowS: parsed.windowS === 300 ? 300 : 900,
    };
  } catch {
    return defaultScope;
  }
}

function saveScope(scope: Scope) {
  try {
    localStorage.setItem(site.scopeKey, JSON.stringify(scope));
  } catch {
    /* scope still works for this session */
  }
}

const ScopeContext = createContext<ScopeContextValue>({
  ...defaultScope,
  setNamespace: () => {},
  setWindowS: () => {},
  namespaces: [],
  setNamespaces: () => {},
});

export function ScopeProvider({ children }: { children: ReactNode }) {
  const [scope, setScope] = useState<Scope>(readScope);
  const [namespaces, setNamespacesState] = useState<string[]>([]);

  const setNamespace = useCallback((namespace: string) => {
    setScope((s) => {
      const next = { ...s, namespace };
      saveScope(next);
      return next;
    });
  }, []);
  const setWindowS = useCallback((windowS: WindowSeconds) => {
    setScope((s) => {
      const next = { ...s, windowS };
      saveScope(next);
      return next;
    });
  }, []);
  const setNamespaces = useCallback((list: string[]) => {
    setNamespacesState((prev) => {
      const next = [...new Set(list)].sort();
      return prev.length === next.length && prev.every((n, i) => n === next[i]) ? prev : next;
    });
  }, []);

  const value = useMemo(
    () => ({ ...scope, setNamespace, setWindowS, namespaces, setNamespaces }),
    [scope, setNamespace, setWindowS, namespaces, setNamespaces],
  );
  return <ScopeContext.Provider value={value}>{children}</ScopeContext.Provider>;
}

// eslint-disable-next-line react-refresh/only-export-components -- context hook
export function useScope() {
  return useContext(ScopeContext);
}
