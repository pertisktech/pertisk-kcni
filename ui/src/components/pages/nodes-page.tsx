import { useMemo, useState } from "react";
import { Search, Server, TriangleAlert } from "lucide-react";
import {
  EmptyState,
  FillBar,
  Loading,
  PageHeading,
  QueryError,
  Status,
  TimeAgo,
  UpdatedAt,
} from "@/components/ops/shared";
import { api } from "@/lib/api";
import type { AgentNode } from "@/lib/api-types";
import { formatNumber, formatPercent } from "@/lib/format";
import { useNow, usePoll } from "@/hooks/use-poll";
import { usePageTitle } from "@/hooks/use-page-title";

function nodeState(n: AgentNode): { label: string; tone: "success" | "warning" | "error" } {
  if (!n.available) return { label: "Unavailable", tone: "error" };
  if (!n.ready) return { label: "Not ready", tone: "warning" };
  return { label: "Ready", tone: "success" };
}

const ratio = (a: number, b: number) => (b > 0 ? a / b : 0);

function Meter({
  label,
  used,
  total,
  suffix,
}: {
  label: string;
  used: number;
  total: number;
  suffix?: string;
}) {
  return (
    <div className="node-meter">
      <div className="node-meter-label">
        <span>{label}</span>
        <span className="font-mono">
          {formatNumber(used)} / {formatNumber(total)}
          {suffix ? ` ${suffix}` : ""}
        </span>
      </div>
      <FillBar
        ratio={ratio(used, total)}
        label={`${label} ${formatPercent(ratio(used, total), 0)}`}
      />
    </div>
  );
}

function NodeCard({ node, now }: { node: AgentNode; now: number }) {
  const state = nodeState(node);
  const drops = Object.entries(node.drops)
    .filter(([, v]) => v > 0)
    .sort((a, b) => b[1] - a[1]);
  const ipamTotal = node.ipam_allocated + node.ipam_free;
  return (
    <article className="model-record node-card">
      <div className="section-heading">
        <span className="provider-label font-mono">{node.ip}</span>
        <Status tone={state.tone}>{state.label}</Status>
      </div>
      <h2>{node.name}</h2>
      <p className="model-info">
        {node.version ? `agent ${node.version}` : "agent version unknown"}
        {node.kernel ? ` · kernel ${node.kernel}` : ""}
        {" · seen "}
        <TimeAgo ts={node.last_seen_ms} now={now} />
      </p>
      <dl className="kv-list compact">
        <div>
          <dt>Pod CIDR</dt>
          <dd className="font-mono">{node.pod_cidr ?? "—"}</dd>
        </div>
        {node.pod_cidr_v6 && (
          <div>
            <dt>Pod CIDR v6</dt>
            <dd className="font-mono">{node.pod_cidr_v6}</dd>
          </div>
        )}
        <div>
          <dt>Overlay peers</dt>
          <dd className="font-mono">{formatNumber(node.peers)}</dd>
        </div>
      </dl>
      <Meter label="Endpoints" used={node.endpoints} total={node.endpoint_capacity} />
      <Meter
        label="IPAM allocated"
        used={node.ipam_allocated}
        total={ipamTotal}
        suffix={`(${formatNumber(node.ipam_free)} free)`}
      />
      {node.flows.enabled ? (
        <>
          <Meter label="Flow ring" used={node.flows.ring_len} total={node.flows.ring_cap} />
          <Meter
            label="Flow tracking"
            used={node.flows.track_entries}
            total={node.flows.track_capacity}
          />
          <div className="health-values">
            <span>
              Events <b>{formatNumber(node.flows.events_total)}</b>
            </span>
            <span>
              Edges <b>{formatNumber(node.flows.edges)}</b>
            </span>
            <span className={node.flows.rate_limited ? "text-warning" : undefined}>
              Rate-limited <b>{formatNumber(node.flows.rate_limited)}</b>
            </span>
            <span className={node.flows.lost ? "error-text" : undefined}>
              Lost <b>{formatNumber(node.flows.lost)}</b>
            </span>
          </div>
        </>
      ) : (
        <p className="text-muted-foreground text-xs mt-3">
          Flow observation disabled on this node.
        </p>
      )}
      <div className="node-drops">
        <h3>Drops by reason</h3>
        {drops.length ? (
          <ul>
            {drops.slice(0, 6).map(([reason, count]) => (
              <li key={reason}>
                <span>{reason}</span>
                <b className="font-mono">{formatNumber(count)}</b>
              </li>
            ))}
            {drops.length > 6 && (
              <li className="text-muted-foreground">+{drops.length - 6} more</li>
            )}
          </ul>
        ) : (
          <p className="text-muted-foreground text-xs">No drops recorded.</p>
        )}
      </div>
      {node.error && (
        <div className="query-error compact" role="alert">
          <TriangleAlert size={14} />
          <span>{node.error}</span>
        </div>
      )}
    </article>
  );
}

export function NodesPage() {
  usePageTitle("Nodes");
  const now = useNow(5000);
  const [query, setQuery] = useState("");
  const [state, setState] = useState("");
  const { data, error, loading, updatedAt, refresh } = usePoll("nodes", (signal) =>
    api.nodes(signal),
  );
  const nodes = useMemo(() => data?.nodes ?? [], [data]);
  const rows = nodes
    .filter((n) => `${n.name} ${n.ip}`.toLowerCase().includes(query.trim().toLowerCase()))
    .filter((n) => !state || nodeState(n).label === state)
    .sort((a, b) => a.name.localeCompare(b.name));

  return (
    <>
      <PageHeading
        title="Nodes"
        description="Agent health, datapath capacity and flow observation per node."
        actions={<UpdatedAt ts={updatedAt} loading={loading} />}
      />
      <QueryError error={error} onRetry={refresh} />
      {!data ? (
        !error && <Loading />
      ) : (
        <>
          <div className="ops-summary mb-6">
            <div>
              <small>Nodes</small>
              <strong className="font-mono">{nodes.length}</strong>
            </div>
            <div>
              <small>Ready</small>
              <strong className="font-mono text-success">
                {nodes.filter((n) => n.ready).length}
              </strong>
            </div>
            <div>
              <small>Agents available</small>
              <strong className="font-mono">{nodes.filter((n) => n.available).length}</strong>
            </div>
            <div>
              <small>Endpoints</small>
              <strong className="font-mono">
                {formatNumber(nodes.reduce((s, n) => s + n.endpoints, 0))}
              </strong>
            </div>
            <div>
              <small>Lost flow events</small>
              <strong className="font-mono">
                {formatNumber(nodes.reduce((s, n) => s + n.flows.lost, 0))}
              </strong>
            </div>
          </div>
          <div className="filter-bar">
            <label className="search-input">
              <Search size={15} />
              <input
                aria-label="Search nodes"
                placeholder="Search nodes…"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
              />
            </label>
            <select
              aria-label="Node status"
              value={state}
              onChange={(e) => setState(e.target.value)}
            >
              <option value="">All statuses</option>
              <option>Ready</option>
              <option>Not ready</option>
              <option>Unavailable</option>
            </select>
          </div>
          <div className="model-catalog">
            {rows.map((n) => (
              <NodeCard key={n.name} node={n} now={now} />
            ))}
          </div>
          {!rows.length && (
            <EmptyState icon={Server} title="No nodes">
              {nodes.length
                ? "No nodes match the filters."
                : "No agents have registered with the relay."}
            </EmptyState>
          )}
        </>
      )}
    </>
  );
}
