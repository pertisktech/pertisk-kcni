import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronLeft, ChevronRight, Download, Pause, Play, Search, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { PageHeading, QueryError, Status } from "@/components/ops/shared";
import { FlowDrawer, FlowsTable } from "@/components/ops/flow-components";
import { useScope } from "@/components/ops/scope";
import { exportPrefix } from "@/config/site";
import { api } from "@/lib/api";
import type { Flow } from "@/lib/api-types";
import {
  MAX_FLOW_ROWS,
  downloadText,
  flowSearchKeys,
  type FlowSearch,
  flowFiltersToQuery,
  flowsToCsv,
  matchesFlowFilters,
  mergeFlows,
  verdictOptions,
  type FlowFilters,
} from "@/lib/flows";
import { formatNumber } from "@/lib/format";
import { useFlowStream } from "@/hooks/use-flow-stream";
import { useNow, usePoll } from "@/hooks/use-poll";
import { usePageTitle } from "@/hooks/use-page-title";

const PAGE_SIZE = 100;
const SNAPSHOT_LIMIT = 500;

function useDebounced<T>(value: T, ms: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const id = setTimeout(() => setDebounced(value), ms);
    return () => clearTimeout(id);
  }, [value, ms]);
  return debounced;
}

const protoOptions = ["tcp", "udp", "icmp", "icmpv6", "sctp"];
const kindOptions = [
  { value: "new", label: "New" },
  { value: "close", label: "Close" },
  { value: "drop", label: "Drop" },
];

export function FlowsPage({
  search,
  onSearchChange,
}: {
  search: FlowSearch;
  onSearchChange: (next: FlowSearch) => void;
}) {
  usePageTitle("Flows");
  const { namespace, setNamespace, namespaces } = useScope();
  const [q, setQ] = useState(search.q ?? "");
  const [port, setPort] = useState(search.port ?? "");
  const debouncedQ = useDebounced(q, 300);
  const debouncedPort = useDebounced(port, 300);
  const [live, setLive] = useState(true);
  const [rows, setRows] = useState<Flow[]>([]);
  const [page, setPage] = useState(0);
  const [selected, setSelected] = useState<Flow | null>(null);
  const now = useNow(5000);

  const update = useCallback(
    (patch: Partial<FlowSearch>) => {
      const next: FlowSearch = { ...search, ...patch };
      for (const key of flowSearchKeys) if (!next[key]) delete next[key];
      onSearchChange(next);
    },
    [search, onSearchChange],
  );

  // Push debounced text inputs to the URL.
  useEffect(() => {
    if ((search.q ?? "") !== debouncedQ || (search.port ?? "") !== debouncedPort) {
      update({ q: debouncedQ, port: debouncedPort });
    }
  }, [debouncedQ, debouncedPort, search.q, search.port, update]);

  const filters: FlowFilters = useMemo(
    () => ({
      namespace,
      verdict: search.verdict ?? "",
      kind: search.kind ?? "",
      proto: search.proto ?? "",
      port: search.port ?? "",
      q: search.q ?? "",
    }),
    [namespace, search.verdict, search.kind, search.proto, search.port, search.q],
  );
  const query = useMemo(
    () =>
      flowFiltersToQuery(filters, {
        ...(search.src && { src: search.src }),
        ...(search.dst && { dst: search.dst }),
      }),
    [filters, search.src, search.dst],
  );
  const queryKey = JSON.stringify(query);

  // Snapshot on filter change (and when live is resumed), then the stream appends.
  const snapshot = usePoll(
    `flows:${queryKey}:${live}`,
    (signal) => api.flows({ ...query, limit: SNAPSHOT_LIMIT }, signal),
    0,
  );
  useEffect(() => {
    setRows([]);
    setPage(0);
  }, [queryKey]);
  const snapshotFlows = snapshot.data?.flows;
  useEffect(() => {
    if (snapshotFlows) setRows((prev) => mergeFlows(prev, snapshotFlows));
  }, [snapshotFlows]);

  const onFlows = useCallback(
    (batch: Flow[]) => {
      const accepted = batch.filter((f) => matchesFlowFilters(f, filters));
      if (accepted.length) setRows((prev) => mergeFlows(prev, accepted, MAX_FLOW_ROWS));
    },
    [filters],
  );
  const streamStatus = useFlowStream(api.flowStreamUrl(query), live, onFlows);

  const pageRows = rows.slice(page * PAGE_SIZE, page * PAGE_SIZE + PAGE_SIZE);
  const clear = () => {
    setQ("");
    setPort("");
    onSearchChange({});
  };
  const edgeFilter = search.src || search.dst;

  return (
    <>
      <PageHeading
        title="Flows"
        description="Every connection the node agents observe, with verdicts and service translation."
        actions={
          <>
            <Status
              tone={!live ? "neutral" : streamStatus === "open" ? "success" : "warning"}
              title="Live stream status"
            >
              {!live ? "Paused" : streamStatus === "open" ? "Live" : "Connecting"}
            </Status>
            <Button
              variant="outline"
              size="sm"
              onClick={() => setLive((v) => !v)}
              aria-pressed={!live}
            >
              {live ? <Pause /> : <Play />}
              {live ? "Pause" : "Resume"}
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={!rows.length}
              onClick={() => downloadText(`${exportPrefix}-flows.csv`, flowsToCsv(rows))}
            >
              <Download />
              Export CSV
            </Button>
          </>
        }
      />
      <div className="filter-bar flow-filters">
        <div className="search-input">
          <Search size={15} />
          <input
            placeholder="Search pod, workload, IP, reason, policy…"
            aria-label="Search flows"
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
        </div>
        <select
          aria-label="Filter namespace"
          value={namespace}
          onChange={(e) => setNamespace(e.target.value)}
        >
          <option value="">All namespaces</option>
          {(namespace && !namespaces.includes(namespace)
            ? [namespace, ...namespaces]
            : namespaces
          ).map((ns) => (
            <option key={ns} value={ns}>
              {ns}
            </option>
          ))}
        </select>
        <select
          aria-label="Filter verdict"
          value={search.verdict ?? ""}
          onChange={(e) => update({ verdict: e.target.value })}
        >
          <option value="">All verdicts</option>
          {verdictOptions.map((v) => (
            <option key={v.value} value={v.value}>
              {v.label}
            </option>
          ))}
        </select>
        <select
          aria-label="Filter kind"
          value={search.kind ?? ""}
          onChange={(e) => update({ kind: e.target.value })}
        >
          <option value="">All kinds</option>
          {kindOptions.map((k) => (
            <option key={k.value} value={k.value}>
              {k.label}
            </option>
          ))}
        </select>
        <select
          aria-label="Filter protocol"
          value={search.proto ?? ""}
          onChange={(e) => update({ proto: e.target.value })}
        >
          <option value="">All protocols</option>
          {protoOptions.map((p) => (
            <option key={p} value={p}>
              {p.toUpperCase()}
            </option>
          ))}
        </select>
        <input
          className="port-input"
          aria-label="Filter port"
          placeholder="Port"
          inputMode="numeric"
          value={port}
          onChange={(e) => setPort(e.target.value.replace(/[^0-9]/g, ""))}
        />
        <Button variant="ghost" size="icon" aria-label="Clear filters" onClick={clear}>
          <X />
        </Button>
      </div>
      {edgeFilter && (
        <div className="filter-chips">
          <span className="subtle-badge">
            Edge {search.src ?? "*"} → {search.dst ?? "*"}
          </span>
          <Button variant="ghost" size="sm" onClick={() => update({ src: "", dst: "" })}>
            <X />
            Clear edge filter
          </Button>
        </div>
      )}
      <QueryError error={snapshot.error} onRetry={snapshot.refresh} />
      <section className="panel">
        <div className="panel-heading">
          <h2>
            Flow log <span className="subtle-badge ml-2">{formatNumber(rows.length)}</span>
          </h2>
          <span className="text-muted-foreground text-xs">
            {snapshot.data && (
              <>
                {formatNumber(snapshot.data.total)} matched in relay buffer
                {snapshot.data.lost > 0 && (
                  <span className="text-warning"> · {formatNumber(snapshot.data.lost)} lost</span>
                )}
                {" · "}
              </>
            )}
            showing up to {formatNumber(MAX_FLOW_ROWS)} rows
          </span>
        </div>
        <FlowsTable
          rows={pageRows}
          onSelect={setSelected}
          now={now}
          emptyTitle={snapshot.loading && !snapshot.data ? "Loading flows…" : "No flows"}
          emptyHint={
            snapshot.loading && !snapshot.data
              ? "Fetching the latest flows from the relay."
              : live
                ? "Waiting for flows that match the current filters."
                : "No flows match the current filters."
          }
        />
        <div className="pagination">
          <span>
            {rows.length
              ? `${page * PAGE_SIZE + 1}–${Math.min(page * PAGE_SIZE + PAGE_SIZE, rows.length)}`
              : "0"}{" "}
            of {formatNumber(rows.length)} flows
          </span>
          <Button
            variant="outline"
            size="icon"
            aria-label="Previous page"
            disabled={page === 0}
            onClick={() => setPage(page - 1)}
          >
            <ChevronLeft />
          </Button>
          <Button
            variant="outline"
            size="icon"
            aria-label="Next page"
            disabled={(page + 1) * PAGE_SIZE >= rows.length}
            onClick={() => setPage(page + 1)}
          >
            <ChevronRight />
          </Button>
        </div>
      </section>
      <FlowDrawer flow={selected} onClose={() => setSelected(null)} />
    </>
  );
}
