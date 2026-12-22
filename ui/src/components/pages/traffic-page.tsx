import { useMemo, useState } from "react";
import { Link } from "@tanstack/react-router";
import { ArrowDown, ArrowUp, BarChart3, ChevronDown, Download, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { EmptyState, Loading, PageHeading, QueryError, UpdatedAt } from "@/components/ops/shared";
import { ChartLegend, SeriesChart, type SeriesDef } from "@/components/ops/charts";
import { useScope } from "@/components/ops/scope";
import { exportPrefix } from "@/config/site";
import { api } from "@/lib/api";
import type { TrafficGroup, TrafficRow } from "@/lib/api-types";
import { downloadText } from "@/lib/flows";
import { formatBytes, formatNumber } from "@/lib/format";
import { usePoll } from "@/hooks/use-poll";
import { usePageTitle } from "@/hooks/use-page-title";

const bytesSeries: SeriesDef[] = [{ key: "bytes", name: "Bytes", color: "var(--chart-2)" }];
const flowsSeries: SeriesDef[] = [{ key: "flows", name: "Flows", color: "var(--chart-1)" }];

type SortKey = "key" | "tx_bytes" | "rx_bytes" | "flows" | "drops" | "peers";

function RowLabel({ row, group }: { row: TrafficRow; group: TrafficGroup }) {
  if (group === "workload" && row.namespace && row.workload) {
    return (
      <Link
        to="/workloads/$namespace/$name"
        params={{ namespace: row.namespace, name: row.workload }}
        className="identity-link font-mono"
      >
        {row.key}
      </Link>
    );
  }
  return <span className="font-mono">{row.key}</span>;
}

export function TrafficPage() {
  usePageTitle("Traffic");
  const { namespace, windowS } = useScope();
  const [group, setGroup] = useState<TrafficGroup>("namespace");
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({
    key: "tx_bytes",
    desc: true,
  });
  const { data, error, loading, updatedAt, refresh } = usePoll(
    `traffic:${group}:${namespace}:${windowS}`,
    (signal) => api.traffic(group, namespace, windowS, signal),
  );

  const rows = useMemo(() => {
    const list = (data?.rows ?? []).filter((r) =>
      r.key.toLowerCase().includes(query.trim().toLowerCase()),
    );
    const dir = sort.desc ? -1 : 1;
    return [...list].sort((a, b) =>
      sort.key === "key" ? a.key.localeCompare(b.key) * dir : (a[sort.key] - b[sort.key]) * dir,
    );
  }, [data, query, sort]);

  const totals = useMemo(
    () =>
      (data?.rows ?? []).reduce(
        (t, r) => ({
          tx: t.tx + r.tx_bytes,
          rx: t.rx + r.rx_bytes,
          flows: t.flows + r.flows,
          drops: t.drops + r.drops,
        }),
        { tx: 0, rx: 0, flows: 0, drops: 0 },
      ),
    [data],
  );

  const header = (key: SortKey, label: string, numeric = true) => (
    <th className={numeric ? "numeric" : undefined}>
      <button
        type="button"
        className="sort-button"
        onClick={() => setSort((s) => ({ key, desc: s.key === key ? !s.desc : key !== "key" }))}
      >
        {label}
        {sort.key === key && (sort.desc ? <ArrowDown size={11} /> : <ArrowUp size={11} />)}
      </button>
    </th>
  );

  return (
    <>
      <PageHeading
        title="Traffic"
        description="Bytes, flows and drops grouped by namespace or workload."
        actions={
          <>
            <UpdatedAt ts={updatedAt} loading={loading} />
            <Button
              variant="outline"
              size="sm"
              disabled={!rows.length}
              onClick={() =>
                downloadText(
                  `${exportPrefix}-traffic-${group}.csv`,
                  [
                    "key,namespace,workload,tx_bytes,rx_bytes,flows,drops,peers",
                    ...rows.map((r) =>
                      [
                        r.key,
                        r.namespace ?? "",
                        r.workload ?? "",
                        r.tx_bytes,
                        r.rx_bytes,
                        r.flows,
                        r.drops,
                        r.peers,
                      ]
                        .map((v) =>
                          /[",\n]/.test(String(v)) ? `"${String(v).replace(/"/g, '""')}"` : v,
                        )
                        .join(","),
                    ),
                  ].join("\n") + "\n",
                )
              }
            >
              <Download />
              Export
            </Button>
          </>
        }
      />
      <div className="filter-bar">
        <div className="select-wrap">
          <select
            aria-label="Group by"
            value={group}
            onChange={(e) => setGroup(e.target.value as TrafficGroup)}
          >
            <option value="namespace">Group by namespace</option>
            <option value="workload">Group by workload</option>
          </select>
          <ChevronDown size={13} />
        </div>
        <div className="search-input">
          <Search size={15} />
          <input
            placeholder={`Filter ${group}s…`}
            aria-label="Filter rows"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
      </div>
      <QueryError error={error} onRetry={refresh} />
      {!data ? (
        !error && <Loading />
      ) : (
        <>
          <div className="ops-summary">
            <div>
              <small>Transmitted</small>
              <strong className="font-mono">{formatBytes(totals.tx)}</strong>
            </div>
            <div>
              <small>Received</small>
              <strong className="font-mono">{formatBytes(totals.rx)}</strong>
            </div>
            <div>
              <small>Flows</small>
              <strong className="font-mono">{formatNumber(totals.flows)}</strong>
            </div>
            <div>
              <small>Drops</small>
              <strong className={totals.drops ? "font-mono text-warning" : "font-mono"}>
                {formatNumber(totals.drops)}
              </strong>
            </div>
          </div>
          <div className="chart-grid">
            <section className="ops-section">
              <div className="panel-heading">
                <div>
                  <h2>Bytes</h2>
                  <p>Bytes per sample in the selected scope</p>
                </div>
                <ChartLegend series={bytesSeries} />
              </div>
              <SeriesChart data={data.series} series={bytesSeries} format={formatBytes} stacked />
            </section>
            <section className="ops-section">
              <div className="panel-heading">
                <div>
                  <h2>Flows</h2>
                  <p>Flows per sample in the selected scope</p>
                </div>
                <ChartLegend series={flowsSeries} />
              </div>
              <SeriesChart data={data.series} series={flowsSeries} format={formatNumber} stacked />
            </section>
          </div>
          <section className="panel mt-6">
            <div className="panel-heading">
              <h2>
                By {group} <span className="subtle-badge ml-2">{rows.length}</span>
              </h2>
            </div>
            <div className="table-scroll">
              <table className="data-table">
                <thead>
                  <tr>
                    {header("key", group === "namespace" ? "Namespace" : "Workload", false)}
                    {header("tx_bytes", "TX bytes")}
                    {header("rx_bytes", "RX bytes")}
                    {header("flows", "Flows")}
                    {header("drops", "Drops")}
                    {header("peers", "Peers")}
                  </tr>
                </thead>
                <tbody>
                  {rows.map((r) => (
                    <tr key={r.key} className="static-row">
                      <td>
                        <RowLabel row={r} group={group} />
                      </td>
                      <td className="font-mono numeric">{formatBytes(r.tx_bytes)}</td>
                      <td className="font-mono numeric">{formatBytes(r.rx_bytes)}</td>
                      <td className="font-mono numeric">{formatNumber(r.flows)}</td>
                      <td
                        className={r.drops ? "font-mono numeric text-warning" : "font-mono numeric"}
                      >
                        {formatNumber(r.drops)}
                      </td>
                      <td className="font-mono numeric">{formatNumber(r.peers)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {!rows.length && (
                <EmptyState icon={BarChart3} title="No traffic">
                  Nothing was observed for this scope and window.
                </EmptyState>
              )}
            </div>
          </section>
        </>
      )}
    </>
  );
}
