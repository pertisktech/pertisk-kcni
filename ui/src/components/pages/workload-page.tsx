import { Link } from "@tanstack/react-router";
import {
  Activity,
  ArrowDownLeft,
  ArrowUpRight,
  Boxes,
  Gauge,
  ShieldAlert,
  Waypoints,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  EmptyState,
  HealthBadge,
  KindIcon,
  Loading,
  MetricCard,
  PageHeading,
  QueryError,
  Status,
  UpdatedAt,
} from "@/components/ops/shared";
import { useScope } from "@/components/ops/scope";
import { api } from "@/lib/api";
import type { WorkloadPeer } from "@/lib/api-types";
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

/** Aggregate drop ratio over a workload's edges: drops / flows. */
function dropRatio(peers: WorkloadPeer[]): number {
  const flows = peers.reduce((n, p) => n + p.edge.flows, 0);
  const drops = peers.reduce((n, p) => n + p.edge.drops, 0);
  return flows > 0 ? drops / flows : 0;
}

function PeerTable({
  title,
  icon: Icon,
  peers,
  direction,
  selfId,
}: {
  title: string;
  icon: typeof ArrowDownLeft;
  peers: WorkloadPeer[];
  direction: "in" | "out";
  selfId: string;
}) {
  const rows = [...peers].sort((a, b) => b.edge.flows_per_s - a.edge.flows_per_s);
  return (
    <section className="panel">
      <div className="panel-heading">
        <div className="health-title">
          <Icon size={15} className="text-muted-foreground" />
          <h2>{title}</h2>
          <span className="subtle-badge">{peers.length}</span>
        </div>
      </div>
      <div className="table-scroll">
        <table className="data-table">
          <thead>
            <tr>
              <th>Peer</th>
              <th>Verdict</th>
              <th className="numeric">Flows/s</th>
              <th className="numeric">Bytes</th>
              <th className="numeric">Drops</th>
              <th className="numeric">Denies</th>
              <th className="numeric">RST</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {rows.map(({ peer, edge }) => {
              const wl = graphNodeWorkload(peer);
              return (
                <tr key={edge.id} className="static-row">
                  <td>
                    <span className="identity-label">
                      <KindIcon kind={peer.kind} size={12} />
                      {wl ? (
                        <Link
                          to="/workloads/$namespace/$name"
                          params={wl}
                          className="identity-link"
                        >
                          {peer.label}
                        </Link>
                      ) : (
                        <span>{peer.label}</span>
                      )}
                    </span>
                  </td>
                  <td>
                    <Status
                      tone={
                        edge.verdict === "denied"
                          ? "error"
                          : edge.verdict === "mixed"
                            ? "warning"
                            : "success"
                      }
                    >
                      {edge.verdict}
                    </Status>
                  </td>
                  <td className="font-mono numeric">{formatRate(edge.flows_per_s)}</td>
                  <td className="font-mono numeric">{formatBytes(edge.bytes)}</td>
                  <td className={edge.drops ? "font-mono numeric error-text" : "font-mono numeric"}>
                    {formatNumber(edge.drops)}
                  </td>
                  <td
                    className={
                      edge.policy_denies ? "font-mono numeric text-warning" : "font-mono numeric"
                    }
                  >
                    {formatNumber(edge.policy_denies)}
                  </td>
                  <td className="font-mono numeric">{formatNumber(edge.rsts)}</td>
                  <td>
                    <Button asChild variant="ghost" size="sm">
                      <Link
                        to="/flows"
                        search={
                          direction === "in"
                            ? { src: peer.id, dst: selfId }
                            : { src: selfId, dst: peer.id }
                        }
                      >
                        Flows
                      </Link>
                    </Button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {!rows.length && (
          <EmptyState
            icon={Waypoints}
            title={`No ${direction === "in" ? "inbound" : "outbound"} traffic`}
          >
            Nothing observed in this window.
          </EmptyState>
        )}
      </div>
    </section>
  );
}

export function WorkloadPage({ namespace, name }: { namespace: string; name: string }) {
  usePageTitle(`${namespace}/${name}`);
  const { windowS } = useScope();
  const { data, error, loading, updatedAt, refresh } = usePoll(
    `workload:${namespace}/${name}:${windowS}`,
    (signal) => api.workload(namespace, name, windowS, signal),
  );
  const wl = data?.workload;
  const ratio = data ? dropRatio([...data.inbound, ...data.outbound]) : 0;

  return (
    <>
      <PageHeading
        title={
          <span className="workload-title">
            <KindIcon kind="workload" size={18} />
            <span>
              <span className="text-muted-foreground">{namespace}/</span>
              {name}
            </span>
            {wl && <HealthBadge health={wl.health} />}
          </span>
        }
        description={
          wl?.workload_kind
            ? `${wl.workload_kind} in namespace ${namespace}`
            : `Workload in namespace ${namespace}`
        }
        actions={
          <>
            <UpdatedAt ts={updatedAt} loading={loading} />
            <Button asChild variant="outline" size="sm">
              <Link to="/flows" search={{ q: `${namespace}/${name}` }}>
                Flows
              </Link>
            </Button>
          </>
        }
      />
      <QueryError error={error} onRetry={refresh} />
      {!data || !wl ? (
        !error && <Loading />
      ) : (
        <>
          <div className="metric-grid">
            <MetricCard
              label="Flows"
              value={formatRate(wl.flows_per_s)}
              unit="/s"
              icon={Activity}
            />
            <MetricCard
              label="Throughput"
              value={formatBytesRate(wl.bytes_per_s)}
              icon={Gauge}
              tone="cyan"
            />
            <MetricCard
              label="Drop ratio"
              value={formatPercent(ratio)}
              icon={ShieldAlert}
              tone={ratio > 0.05 ? "amber" : "pink"}
              foot={<span>{formatNumber(wl.drops)} drops in window</span>}
            />
            <MetricCard
              label="Pods"
              value={formatNumber(data.pods.length)}
              icon={Boxes}
              tone="violet"
            />
          </div>
          <div className="chart-grid">
            <PeerTable
              title="Inbound"
              icon={ArrowDownLeft}
              peers={data.inbound}
              direction="in"
              selfId={wl.id}
            />
            <PeerTable
              title="Outbound"
              icon={ArrowUpRight}
              peers={data.outbound}
              direction="out"
              selfId={wl.id}
            />
          </div>
          <section className="panel mt-6">
            <div className="panel-heading">
              <div className="health-title">
                <h2>Pods</h2>
                <span className="subtle-badge">{data.pods.length}</span>
              </div>
            </div>
            <div className="table-scroll">
              <table className="data-table">
                <thead>
                  <tr>
                    <th>Pod</th>
                    <th>IP</th>
                    <th>Node</th>
                    <th>Phase</th>
                  </tr>
                </thead>
                <tbody>
                  {data.pods.map((p) => (
                    <tr key={p.name} className="static-row">
                      <td className="font-mono">{p.name}</td>
                      <td className="font-mono">{p.ip || "—"}</td>
                      <td>{p.node ?? "—"}</td>
                      <td>
                        {p.phase ? (
                          <Status
                            tone={
                              p.phase === "Running"
                                ? "success"
                                : p.phase === "Failed"
                                  ? "error"
                                  : "warning"
                            }
                          >
                            {p.phase}
                          </Status>
                        ) : (
                          "—"
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {!data.pods.length && <EmptyState icon={Boxes} title="No pods" />}
            </div>
          </section>
        </>
      )}
    </>
  );
}
