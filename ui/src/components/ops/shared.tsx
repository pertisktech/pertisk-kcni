import { useEffect, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate, useRouterState, type LinkProps } from "@tanstack/react-router";
import type { LucideIcon } from "lucide-react";
import {
  LayoutDashboard,
  Waypoints,
  ListTree,
  BarChart3,
  Network,
  ShieldAlert,
  Server,
  Boxes,
  FileCog,
  PanelLeftClose,
  PanelLeftOpen,
  ChevronRight,
  ChevronDown,
  Search,
  X,
  LogOut,
  CalendarClock,
  Layers,
  TriangleAlert,
  RefreshCw,
  Loader2,
  Box,
  Globe,
  Monitor,
  CircleHelp,
} from "lucide-react";
import { ThemeToggle } from "./theme";
import { useScope, windowOptions, type WindowSeconds } from "./scope";
import { needsLogin, useSession } from "./session";
import { Logo } from "@/components/brand/logo";
import { Button } from "@/components/ui/button";
import { site } from "@/config/site";
import { api, errorMessage } from "@/lib/api";
import type { GraphNodeKind, Health } from "@/lib/api-types";
import { formatAbsolute, formatRelative } from "@/lib/format";
import type { Tone } from "@/lib/flows";
import { usePoll } from "@/hooks/use-poll";
import { cn } from "@/lib/utils";

type NavItem = {
  to: NonNullable<LinkProps["to"]>;
  label: string;
  icon: LucideIcon;
};

const navGroups: { label: string; items: NavItem[] }[] = [
  {
    label: "Monitor",
    items: [
      { to: "/", label: "Overview", icon: LayoutDashboard },
      { to: "/map", label: "Service map", icon: Waypoints },
      { to: "/flows", label: "Flows", icon: ListTree },
      { to: "/traffic", label: "Traffic", icon: BarChart3 },
    ],
  },
  {
    label: "Network",
    items: [
      { to: "/services", label: "Services", icon: Network },
      { to: "/drops", label: "Drops & policy", icon: ShieldAlert },
      { to: "/nodes", label: "Nodes", icon: Server },
    ],
  },
  {
    label: "Cluster",
    items: [
      { to: "/cluster", label: "Cluster", icon: Boxes },
      { to: "/config", label: "Helm config", icon: FileCog },
    ],
  },
];
const nav = navGroups.flatMap((group) => group.items);

function pageLabel(path: string): string {
  if (path.startsWith("/workloads/")) return "Workload";
  return nav.find((n) => n.to === path)?.label ?? "Not found";
}

/** Closes a popover when the user presses Escape or clicks outside `ref`. */
function useDismiss(open: boolean, close: () => void) {
  const ref = useRef<HTMLDivElement>(null);
  const closeRef = useRef(close);
  closeRef.current = close;
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && closeRef.current();
    const onPointer = (e: PointerEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) closeRef.current();
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("pointerdown", onPointer);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("pointerdown", onPointer);
    };
  }, [open]);
  return ref;
}

function ScopeControls() {
  const { namespace, setNamespace, windowS, setWindowS, namespaces } = useScope();
  const options =
    namespace && !namespaces.includes(namespace) ? [namespace, ...namespaces] : namespaces;
  return (
    <>
      <div className="select-wrap scope-select" title="Namespace">
        <Layers size={14} />
        <select
          aria-label="Namespace"
          value={namespace}
          onChange={(e) => setNamespace(e.target.value)}
        >
          <option value="">All namespaces</option>
          {options.map((ns) => (
            <option key={ns} value={ns}>
              {ns}
            </option>
          ))}
        </select>
        <ChevronDown size={13} />
      </div>
      <div className="select-wrap scope-select" title="Time window">
        <CalendarClock size={14} />
        <select
          aria-label="Time window"
          value={windowS}
          onChange={(e) => setWindowS(Number(e.target.value) as WindowSeconds)}
        >
          {windowOptions.map((w) => (
            <option key={w.value} value={w.value}>
              {w.label}
            </option>
          ))}
        </select>
        <ChevronDown size={13} />
      </div>
    </>
  );
}

export function OpsShell({ children }: { children: ReactNode }) {
  const [collapsed, setCollapsed] = useState<boolean | null>(null);
  const [search, setSearch] = useState(false);
  const [query, setQuery] = useState("");
  const path = useRouterState({ select: (s) => s.location.pathname });
  const navigate = useNavigate();
  const searchRef = useDismiss(search, () => setSearch(false));
  const { session, logout } = useSession();
  const { windowS, setNamespaces } = useScope();

  // Namespaces for the scope selector and relay reachability for the footer.
  const status = usePoll(
    needsLogin(session) ? null : `shell:${windowS}`,
    (signal) => api.overview(windowS, signal),
    30000,
  );
  useEffect(() => {
    if (status.data) setNamespaces(status.data.namespaces);
  }, [status.data, setNamespaces]);

  useEffect(() => {
    const narrow = window.matchMedia("(max-width: 900px)");
    setCollapsed(narrow.matches);
    const sync = () => setCollapsed(narrow.matches);
    narrow.addEventListener("change", sync);
    return () => narrow.removeEventListener("change", sync);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setQuery("");
        setSearch(true);
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (window.matchMedia("(max-width: 900px)").matches) setCollapsed(true);
  }, [path]);

  const matches = nav.filter((n) => n.label.toLowerCase().includes(query.trim().toLowerCase()));
  const user =
    session && session.auth_mode !== "none" && session.authenticated ? session.user : undefined;
  const initials = (user ?? "?")
    .replace(/^system:serviceaccount:/, "")
    .split(/[^a-zA-Z0-9]+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((s) => s[0]?.toUpperCase())
    .join("");

  return (
    <div
      className={cn(
        "ops-shell",
        collapsed === null && "sidebar-auto",
        collapsed && "sidebar-collapsed",
      )}
    >
      <aside className="ops-sidebar" id="workspace-menu" aria-label="Main navigation">
        <div className="sidebar-brand-row">
          <Link to="/" className="brand" aria-label={`${site.name} overview`}>
            <Logo />
          </Link>
          <Button
            variant="ghost"
            size="icon"
            className="sidebar-drawer-close"
            title="Collapse sidebar"
            aria-label="Close expanded menu"
            onClick={() => setCollapsed(true)}
          >
            <PanelLeftClose />
          </Button>
        </div>
        <div className="sidebar-spacer" />
        {navGroups.map((group) => (
          <div className="nav-group" key={group.label}>
            <div className="nav-section nav-label">{group.label}</div>
            <nav aria-label={group.label}>
              {group.items.map((n) => (
                <Button
                  asChild
                  variant="ghost"
                  key={n.to}
                  className={cn("nav-item", path === n.to && "active")}
                  title={n.label}
                >
                  <Link
                    to={n.to}
                    aria-label={n.label}
                    aria-current={path === n.to ? "page" : undefined}
                  >
                    <n.icon size={17} />
                    <span className="nav-label">{n.label}</span>
                  </Link>
                </Button>
              ))}
            </nav>
          </div>
        ))}
        <div className="sidebar-bottom">
          {user && (
            <div className="profile">
              <span className="avatar">{initials || "?"}</span>
              <div className="nav-label min-w-0">
                <strong className="truncate" title={user}>
                  {user}
                </strong>
                <small>Kubernetes token</small>
              </div>
              <Button
                variant="ghost"
                size="icon"
                className="nav-label"
                title="Sign out"
                aria-label="Sign out"
                onClick={() => void logout().then(() => navigate({ to: "/login" }))}
              >
                <LogOut />
              </Button>
            </div>
          )}
        </div>
      </aside>
      {collapsed === false && (
        <Button
          variant="ghost"
          className="sidebar-backdrop"
          aria-label="Close menu overlay"
          onClick={() => setCollapsed(true)}
        />
      )}
      <div className="ops-main">
        <header className="topbar">
          <div className="topbar-navigation">
            <Button
              variant="ghost"
              size="icon"
              className="menu-toggle"
              title={collapsed !== false ? "Expand sidebar" : "Collapse sidebar"}
              aria-label={collapsed !== false ? "Expand sidebar" : "Collapse sidebar"}
              aria-controls="workspace-menu"
              aria-expanded={collapsed === false}
              onClick={() => setCollapsed((value) => !value)}
            >
              {collapsed !== false ? <PanelLeftOpen /> : <PanelLeftClose />}
            </Button>
            <div className="breadcrumb">
              <span className="breadcrumb-root">{site.name}</span>
              <ChevronRight size={13} />
              <span>{pageLabel(path)}</span>
            </div>
          </div>
          <div className="top-actions">
            <button
              type="button"
              className="search-trigger"
              aria-label="Search pages"
              onClick={() => {
                setQuery("");
                setSearch(true);
              }}
            >
              <Search />
              <span>Search…</span>
              <kbd>Ctrl K</kbd>
            </button>
            <ScopeControls />
            <ThemeToggle />
            {user && (
              <>
                <span className="avatar small" title={user}>
                  {initials || "?"}
                </span>
                <Button
                  size="icon"
                  variant="ghost"
                  title="Sign out"
                  aria-label="Sign out of relay"
                  onClick={() => void logout().then(() => navigate({ to: "/login" }))}
                >
                  <LogOut />
                </Button>
              </>
            )}
          </div>
        </header>
        {search && (
          <div className="global-search-backdrop">
            <div className="global-search" ref={searchRef} role="dialog" aria-label="Search pages">
              <div className="global-search-input">
                <Search size={16} />
                <input
                  autoFocus
                  placeholder="Jump to a page…"
                  aria-label="Search pages"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  onKeyDown={(e) => {
                    const first = matches[0];
                    if (e.key === "Enter" && first) {
                      setSearch(false);
                      void navigate({ to: first.to });
                    }
                  }}
                />
                <Button
                  size="icon"
                  variant="ghost"
                  aria-label="Close search"
                  onClick={() => setSearch(false)}
                >
                  <X />
                </Button>
              </div>
              <div className="global-search-results">
                {matches.map((n) => (
                  <Link key={n.to} to={n.to} onClick={() => setSearch(false)}>
                    <n.icon size={15} />
                    {n.label}
                    <ChevronRight size={14} />
                  </Link>
                ))}
                {!matches.length && <p>No pages match “{query}”.</p>}
              </div>
            </div>
          </div>
        )}
        <main className="page-content">{children}</main>
        <footer className="page-footer">
          <span>
            {status.error ? (
              <>
                <i className="status-dot error" /> Relay unreachable: {errorMessage(status.error)}
              </>
            ) : status.data ? (
              <>
                <i className="status-dot" /> {status.data.agents_available} of{" "}
                {status.data.nodes_total} agents reporting
              </>
            ) : (
              <>
                <i className="status-dot neutral" /> Connecting to relay…
              </>
            )}
          </span>
          <span>
            {site.name} UI <span className="font-mono">v{site.version}</span>
          </span>
        </footer>
      </div>
    </div>
  );
}

export function PageHeading({
  title,
  description,
  actions,
}: {
  title: ReactNode;
  description: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="page-heading">
      <div>
        <h1>{title}</h1>
        <p>{description}</p>
      </div>
      {actions && <div className="heading-actions">{actions}</div>}
    </div>
  );
}

export function Status({
  tone = "success",
  title,
  children,
}: {
  tone?: Tone;
  title?: string;
  children: ReactNode;
}) {
  return (
    <span className={cn("status-badge", tone !== "success" && tone)} title={title}>
      <i />
      {children}
    </span>
  );
}

const healthTone: Record<Health, Tone> = {
  healthy: "success",
  degraded: "warning",
  failing: "error",
  idle: "neutral",
};

export function HealthBadge({ health }: { health: Health }) {
  return <Status tone={healthTone[health]}>{health[0]?.toUpperCase() + health.slice(1)}</Status>;
}

const kindIcons: Record<GraphNodeKind, LucideIcon> = {
  workload: Box,
  service: Network,
  node: Server,
  world: Globe,
  host: Monitor,
  unknown: CircleHelp,
};

export function KindIcon({ kind, size = 14 }: { kind: GraphNodeKind | string; size?: number }) {
  const Icon = kindIcons[kind as GraphNodeKind] ?? CircleHelp;
  return (
    <span className={cn("kind-icon", `kind-${kind}`)}>
      <Icon size={size} />
    </span>
  );
}

/** Relative time with the absolute timestamp as tooltip. */
export function TimeAgo({ ts, now }: { ts: number; now?: number }) {
  return (
    <time dateTime={new Date(ts).toISOString()} title={formatAbsolute(ts)}>
      {formatRelative(ts, now)}
    </time>
  );
}

/** Inline banner for a failed request; keeps any previously loaded data visible. */
export function QueryError({ error, onRetry }: { error: unknown; onRetry?: () => void }) {
  if (!error) return null;
  return (
    <div className="query-error" role="alert">
      <TriangleAlert size={15} />
      <span>{errorMessage(error)}</span>
      {onRetry && (
        <Button variant="outline" size="sm" onClick={onRetry}>
          <RefreshCw />
          Retry
        </Button>
      )}
    </div>
  );
}

export function EmptyState({
  icon: Icon = Search,
  title,
  children,
}: {
  icon?: LucideIcon;
  title: string;
  children?: ReactNode;
}) {
  return (
    <div className="empty-state">
      <Icon />
      <h3>{title}</h3>
      {children && <p>{children}</p>}
    </div>
  );
}

export function Loading({ label = "Loading…" }: { label?: string }) {
  return (
    <div className="empty-state loading-state" role="status">
      <Loader2 className="animate-spin" />
      <p>{label}</p>
    </div>
  );
}

export function MetricCard({
  label,
  value,
  unit,
  icon: Icon,
  tone = "violet",
  foot,
}: {
  label: string;
  value: ReactNode;
  unit?: string;
  icon: LucideIcon;
  tone?: "violet" | "cyan" | "pink" | "amber";
  foot?: ReactNode;
}) {
  return (
    <div className="metric-card">
      <div className="metric-label">
        {label}
        <span className={`metric-icon tone-${tone}`}>
          <Icon size={15} />
        </span>
      </div>
      <div className="metric-value">
        {value}
        {unit && <span>{unit}</span>}
      </div>
      {foot && <div className="metric-change">{foot}</div>}
    </div>
  );
}

/** Horizontal fill bar, 0..1, with tones that warn when nearly full. */
export function FillBar({ ratio, label }: { ratio: number; label: string }) {
  const pct = Math.max(0, Math.min(1, Number.isFinite(ratio) ? ratio : 0));
  return (
    <div
      className={cn("fill-bar", pct >= 0.9 ? "error" : pct >= 0.75 ? "warning" : undefined)}
      role="meter"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(pct * 100)}
    >
      <i style={{ width: `${pct * 100}%` }} />
    </div>
  );
}

/** Last-updated footer for polled panels. */
export function UpdatedAt({ ts, loading }: { ts: number | undefined; loading: boolean }) {
  return (
    <span className="live-label">
      <i className={cn(loading && "pulse")} />
      {ts ? <>Updated {formatRelative(ts)}</> : "Loading"}
    </span>
  );
}
