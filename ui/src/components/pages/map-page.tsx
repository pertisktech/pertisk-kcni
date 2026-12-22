import { useMemo, useState, type ReactNode } from "react";
import { Link } from "@tanstack/react-router";
import { ArrowRight, ExternalLink, Maximize, Network, RefreshCw, Waypoints, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  EmptyState,
  HealthBadge,
  KindIcon,
  Loading,
  PageHeading,
  QueryError,
  Status,
  TimeAgo,
  UpdatedAt,
} from "@/components/ops/shared";
import { FlowDrawer, VerdictBadge } from "@/components/ops/flow-components";
import { useScope } from "@/components/ops/scope";
import { useTheme } from "@/components/ops/theme";
import { ServiceGraph, type GraphSelection } from "@/components/map/service-graph";
import { api } from "@/lib/api";
import type { Flow, GraphEdge, GraphNode, GraphResponse } from "@/lib/api-types";
import {
  formatBytes,
  formatBytesRate,
  formatNumber,
  formatPercent,
  formatRate,
} from "@/lib/format";
import { graphNodeWorkload } from "@/lib/identity";
import { usePoll } from "@/hooks/use-poll";
import { usePageTitle } from "@/hooks/use-page-title";

function Stat({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div>
      <small>{label}</small>
      <strong>{value}</strong>
    </div>
  );
}

function NodePanel({ node, graph }: { node: GraphNode; graph: GraphResponse }) {
  const wl = graphNodeWorkload(node);
  const inbound = graph.edges.filter((e) => e.target === node.id);
  const outbound = graph.edges.filter((e) => e.source === node.id);
  return (
    <>
      <div className="map-panel-title">
        <KindIcon kind={node.kind} size={16} />
        <div className="min-w-0">
          <h2 className="truncate" title={node.label}>
            {node.label}
          </h2>
          <p>
            {node.kind}
            {node.workload_kind ? ` · ${node.workload_kind}` : ""}
            {node.namespace ? ` · ${node.namespace}` : ""}
          </p>
        </div>
      </div>
      <div className="trace-meta">
        <HealthBadge health={node.health} />
      </div>
      <div className="trace-stats compact">
        <Stat label="Flows/s" value={formatRate(node.flows_per_s)} />
        <Stat label="Throughput" value={formatBytesRate(node.bytes_per_s)} />
        <Stat label="Drops" value={formatNumber(node.drops)} />
        <Stat label="Peers in / out" value={`${inbound.length} / ${outbound.length}`} />
      </div>
      <div className="map-panel-actions">
        {wl && (
          <Button asChild size="sm">
            <Link to="/workloads/$namespace/$name" params={wl}>
              Workload details
              <ArrowRight />
            </Link>
          </Button>
        )}
        <Button asChild size="sm" variant="outline">
          <Link to="/flows" search={{ src: node.id }}>
            Outbound flows
          </Link>
        </Button>
        <Button asChild size="sm" variant="outline">
          <Link to="/flows" search={{ dst: node.id }}>
            Inbound flows
          </Link>
        </Button>
      </div>
    </>
  );
}

function EdgePanel({ edge, graph }: { edge: GraphEdge; graph: GraphResponse }) {
  const [selected, setSelected] = useState<Flow | null>(null);
  const source = graph.nodes.find((n) => n.id === edge.source);
  const target = graph.nodes.find((n) => n.id === edge.target);
  const recent = usePoll(`edge-flows:${edge.source}>${edge.target}`, (signal) =>
    api.flows({ src: edge.source, dst: edge.target, limit: 50 }, signal),
  );
  const verdictTone =
    edge.verdict === "denied" ? "error" : edge.verdict === "mixed" ? "warning" : "success";
  return (
    <>
      <div className="map-panel-title">
        <KindIcon kind="unknown" size={16} />
        <div className="min-w-0">
          <h2 className="edge-title">
            <span className="truncate">{source?.label ?? edge.source}</span>
            <ArrowRight size={13} />
            <span className="truncate">{target?.label ?? edge.target}</span>
          </h2>
          <p>
            {edge.protocols.join(", ") || "—"}
            {edge.ports.length ? ` · ports ${edge.ports.slice(0, 8).join(", ")}` : ""}
            {edge.ports.length > 8 ? "…" : ""}
          </p>
        </div>
      </div>
      <div className="trace-meta">
        <Status tone={verdictTone}>{edge.verdict}</Status>
      </div>
      <div className="trace-stats compact">
        <Stat label="Flows/s" value={formatRate(edge.flows_per_s)} />
        <Stat label="Flows" value={formatNumber(edge.flows)} />
        <Stat label="Throughput" value={formatBytesRate(edge.bytes_per_s)} />
        <Stat label="Bytes" value={formatBytes(edge.bytes)} />
        <Stat label="Packets" value={formatNumber(edge.packets)} />
        <Stat label="Drop ratio" value={formatPercent(edge.drop_ratio)} />
        <Stat label="Drops" value={formatNumber(edge.drops)} />
        <Stat label="Policy denies" value={formatNumber(edge.policy_denies)} />
        <Stat label="TCP resets" value={formatNumber(edge.rsts)} />
      </div>
      <div className="section-heading">
        <h3>Recent flows</h3>
        <Button asChild size="sm" variant="ghost">
          <Link to="/flows" search={{ src: edge.source, dst: edge.target }}>
            Open in Flows <ExternalLink />
          </Link>
        </Button>
      </div>
      <QueryError error={recent.error} onRetry={recent.refresh} />
      {recent.data && recent.data.flows.length > 0 ? (
        <ul className="mini-flow-list">
          {recent.data.flows.map((f) => (
            <li key={f.id}>
              <button type="button" onClick={() => setSelected(f)}>
                <span className="font-mono text-muted-foreground">
                  <TimeAgo ts={f.ts_ms} />
                </span>
                <span className="font-mono">
                  {f.dport}/{f.proto}
                </span>
                <VerdictBadge flow={f} />
                <span className="font-mono numeric">{formatBytes(f.tx_bytes + f.rx_bytes)}</span>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-muted-foreground text-sm py-3">
          {recent.loading && !recent.data ? "Loading…" : "No flows retained for this pair."}
        </p>
      )}
      <FlowDrawer flow={selected} onClose={() => setSelected(null)} />
    </>
  );
}

export function MapPage() {
  usePageTitle("Service map");
  const theme = useTheme();
  const { namespace, windowS } = useScope();
  const [selection, setSelection] = useState<GraphSelection>(null);
  const [layoutNonce, setLayoutNonce] = useState(0);
  const [fitNonce, setFitNonce] = useState(0);
  const { data, error, loading, updatedAt, refresh } = usePoll(
    `graph:${namespace}:${windowS}`,
    (signal) => api.graph(namespace, windowS, signal),
  );

  const nodes = useMemo(() => data?.nodes ?? [], [data]);
  const edges = useMemo(() => data?.edges ?? [], [data]);
  const selectedNode =
    selection?.type === "node" ? nodes.find((n) => n.id === selection.id) : undefined;
  const selectedEdge =
    selection?.type === "edge" ? edges.find((e) => e.id === selection.id) : undefined;
  const panelOpen = Boolean(data && (selectedNode || selectedEdge));

  return (
    <>
      <PageHeading
        title="Service map"
        description="Workloads, services, nodes and the world, connected by observed traffic."
        actions={
          <>
            <UpdatedAt ts={updatedAt} loading={loading} />
            <Button
              variant="outline"
              size="sm"
              onClick={() => setLayoutNonce((n) => n + 1)}
              disabled={!nodes.length}
            >
              <RefreshCw />
              Re-layout
            </Button>
            <Button
              variant="outline"
              size="sm"
              onClick={() => setFitNonce((n) => n + 1)}
              disabled={!nodes.length}
            >
              <Maximize />
              Fit
            </Button>
          </>
        }
      />
      <QueryError error={error} onRetry={refresh} />
      <div className={panelOpen ? "map-layout with-panel" : "map-layout"}>
        <section className="panel map-canvas">
          <div className="map-legend">
            <span>
              <i className="legend-line forwarded" />
              Forwarded
            </span>
            <span>
              <i className="legend-line mixed" />
              Mixed
            </span>
            <span>
              <i className="legend-line denied" />
              Denied
            </span>
            {data && (
              <span className="text-muted-foreground">
                {nodes.length} nodes · {edges.length} edges · {Math.round(data.window_s / 60)} min
              </span>
            )}
          </div>
          <ServiceGraph
            nodes={nodes}
            edges={edges}
            theme={theme}
            selection={selection}
            onSelect={setSelection}
            layoutNonce={layoutNonce}
            fitNonce={fitNonce}
          />
          {!data && !error && (
            <div className="map-overlay">
              <Loading label="Loading service map…" />
            </div>
          )}
          {data && !nodes.length && (
            <div className="map-overlay">
              <EmptyState icon={Waypoints} title="No traffic in this window">
                {namespace
                  ? `No flows involving namespace “${namespace}” were observed. Try all namespaces or a longer window.`
                  : "The node agents have not reported any flows yet."}
              </EmptyState>
            </div>
          )}
        </section>
        {panelOpen && data && (
          <aside className="panel map-panel" aria-label="Selection details">
            <Button
              variant="ghost"
              size="icon"
              className="map-panel-close"
              aria-label="Close details"
              onClick={() => setSelection(null)}
            >
              <X />
            </Button>
            {selectedNode && <NodePanel node={selectedNode} graph={data} />}
            {selectedEdge && <EdgePanel key={selectedEdge.id} edge={selectedEdge} graph={data} />}
          </aside>
        )}
      </div>
      {!panelOpen && data && nodes.length > 0 && (
        <p className="map-hint">
          <Network size={13} /> Click a node or edge for details. Scroll to zoom, drag to pan.
        </p>
      )}
    </>
  );
}
