import { Link } from "@tanstack/react-router";
import {
  Activity,
  ArrowRight,
  Boxes,
  Cable,
  CircleCheck,
  Database,
  Network,
  Server,
  ShieldAlert,
  TriangleAlert,
  Waypoints,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  EmptyState,
  Loading,
  MetricCard,
  PageHeading,
  QueryError,
  UpdatedAt,
} from "@/components/ops/shared";
import { ChartLegend, SeriesChart, type SeriesDef } from "@/components/ops/charts";
import { useScope } from "@/components/ops/scope";
import { api } from "@/lib/api";
import { formatBytes, formatNumber, formatRate } from "@/lib/format";
import { parseWorkloadNodeId } from "@/lib/identity";
import { usePoll } from "@/hooks/use-poll";
import { usePageTitle } from "@/hooks/use-page-title";

const flowSeries: SeriesDef[] = [{ key: "flows", name: "Flows", color: "var(--chart-1)" }];
const dropSeries: SeriesDef[] = [{ key: "drops", name: "Drops", color: "var(--destructive)" }];

function NodeRef({ id, label }: { id: string; label: string }) {
  const wl = parseWorkloadNodeId(id);
  return wl ? (
    <Link to="/workloads/$namespace/$name" params={wl} className="identity-link">
      {label}
    </Link>
  ) : (
    <span>{label}</span>
  );
}

export function OverviewPage() {
  usePageTitle("Overview");
  const { windowS } = useScope();
  const { data, error, loading, updatedAt, refresh } = usePoll(`overview:${windowS}`, (signal) =>
    api.overview(windowS, signal),
  );

  return (
    <>
      <PageHeading
        title="Overview"
        description="Cluster networking at a glance: agents, endpoints, flows and drops."
        actions={<UpdatedAt ts={updatedAt} loading={loading} />}
      />
      <QueryError error={error} onRetry={refresh} />
      {!data ? (
        !error && <Loading />
      ) : (
        <>
          <div className="metric-grid kpi-grid">
            <MetricCard
              label="Nodes ready"
              value={formatNumber(data.nodes_ready)}
              unit={`/ ${formatNumber(data.nodes_total)}`}
              icon={Server}
              tone={data.nodes_ready < data.nodes_total ? "amber" : "violet"}
            />
            <MetricCard
              label="Agents available"
              value={formatNumber(data.agents_available)}
              unit={`/ ${formatNumber(data.nodes_total)}`}
              icon={CircleCheck}
              tone={data.agents_available < data.nodes_total ? "amber" : "cyan"}
            />
            <MetricCard
              label="Endpoints"
              value={formatNumber(data.endpoints)}
              icon={Boxes}
              tone="pink"
            />
            <MetricCard
              label="IPAM free"
              value={formatNumber(data.ipam_free)}
              icon={Database}
              tone="cyan"
              foot={<span>{formatNumber(data.ipam_allocated)} allocated</span>}
            />
            <MetricCard
              label="Overlay peers"
              value={formatNumber(data.peers)}
              icon={Cable}
              tone="violet"
            />
            <MetricCard
              label="Services"
              value={formatNumber(data.services)}
              icon={Network}
              tone="cyan"
            />
            <MetricCard
              label="Flows"
              value={formatRate(data.flows_per_s)}
              unit="/s"
              icon={Activity}
              tone="violet"
            />
            <MetricCard
              label="Drops"
              value={formatRate(data.drops_per_min)}
              unit="/min"
              icon={ShieldAlert}
              tone={data.drops_per_min > 0 ? "amber" : "pink"}
            />
            <MetricCard
              label="Lost events"
              value={formatNumber(data.lost_events)}
              icon={TriangleAlert}
              tone={data.lost_events > 0 ? "amber" : "pink"}
              foot={<span>ring buffer overruns</span>}
            />
          </div>

          <div className="chart-grid">
            <section className="panel">
              <div className="panel-heading">
                <div>
                  <h2>Flows</h2>
                  <p>New flows per sample across all agents</p>
                </div>
                <ChartLegend series={flowSeries} />
              </div>
              <SeriesChart data={data.series} series={flowSeries} format={formatNumber} />
            </section>
            <section className="panel">
              <div className="panel-heading">
                <div>
                  <h2>Drops</h2>
                  <p>Dropped and denied packets per sample</p>
                </div>
                <Button variant="ghost" size="sm" asChild>
                  <Link to="/drops">
                    Drops & policy
                    <ArrowRight />
                  </Link>
                </Button>
              </div>
              <SeriesChart data={data.series} series={dropSeries} format={formatNumber} />
            </section>
          </div>

          <section className="panel recent-panel">
            <div className="panel-heading">
              <div className="health-title">
                <h2>Top talkers</h2>
                <span className="subtle-badge">{data.top_talkers.length}</span>
              </div>
              <Button variant="ghost" size="sm" asChild>
                <Link to="/map">
                  Service map
                  <ArrowRight />
                </Link>
              </Button>
            </div>
            <div className="table-scroll">
              <table className="data-table">
                <thead>
                  <tr>
                    <th>Source</th>
                    <th />
                    <th>Destination</th>
                    <th className="numeric">Bytes</th>
                    <th className="numeric">Flows</th>
                  </tr>
                </thead>
                <tbody>
                  {data.top_talkers.map((t) => (
                    <tr key={`${t.source_id}->${t.target_id}`} className="static-row">
                      <td>
                        <NodeRef id={t.source_id} label={t.source} />
                      </td>
                      <td className="text-muted-foreground">
                        <ArrowRight size={13} />
                      </td>
                      <td>
                        <NodeRef id={t.target_id} label={t.target} />
                      </td>
                      <td className="font-mono numeric">{formatBytes(t.bytes)}</td>
                      <td className="font-mono numeric">{formatNumber(t.flows)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {!data.top_talkers.length && (
                <EmptyState icon={Waypoints} title="No traffic yet">
                  No flows were observed in this window.
                </EmptyState>
              )}
            </div>
          </section>
        </>
      )}
    </>
  );
}
