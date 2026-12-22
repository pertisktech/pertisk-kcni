import { useState } from "react";
import { Link } from "@tanstack/react-router";
import { ArrowRight, ShieldCheck } from "lucide-react";
import { Button } from "@/components/ui/button";
import { EmptyState, Loading, PageHeading, QueryError, UpdatedAt } from "@/components/ops/shared";
import { BarList, ChartLegend, SeriesChart, type SeriesDef } from "@/components/ops/charts";
import { FlowDrawer, FlowsTable } from "@/components/ops/flow-components";
import { useScope } from "@/components/ops/scope";
import { api } from "@/lib/api";
import type { Flow } from "@/lib/api-types";
import { formatNumber } from "@/lib/format";
import { useNow, usePoll } from "@/hooks/use-poll";
import { usePageTitle } from "@/hooks/use-page-title";

const dropSeries: SeriesDef[] = [
  { key: "drops", name: "Drops", color: "var(--destructive)" },
  { key: "policy_denies", name: "Policy denies", color: "var(--warning)" },
];

export function DropsPage() {
  usePageTitle("Drops & policy");
  const { namespace, windowS } = useScope();
  const now = useNow(5000);
  const [selected, setSelected] = useState<Flow | null>(null);
  const drops = usePoll(`drops:${namespace}:${windowS}`, (signal) =>
    api.drops(namespace, windowS, signal),
  );
  const policies = usePoll(
    `policies:${namespace}`,
    (signal) => api.policies(namespace, signal),
    15000,
  );
  const data = drops.data;
  const total = data?.by_reason.reduce((n, r) => n + r.count, 0) ?? 0;
  const denies = data?.by_policy.reduce((n, r) => n + r.count, 0) ?? 0;

  return (
    <>
      <PageHeading
        title="Drops & policy"
        description="Where packets are dropped, which policies deny them, and the policies in force."
        actions={
          <>
            <UpdatedAt ts={drops.updatedAt} loading={drops.loading} />
            <Button asChild variant="outline" size="sm">
              <Link to="/flows" search={{ kind: "drop" }}>
                All drop flows <ArrowRight />
              </Link>
            </Button>
          </>
        }
      />
      <QueryError error={drops.error} onRetry={drops.refresh} />
      {!data ? (
        !drops.error && <Loading />
      ) : (
        <>
          <div className="ops-summary">
            <div>
              <small>Drops in window</small>
              <strong className={total ? "font-mono error-text" : "font-mono"}>
                {formatNumber(total)}
              </strong>
            </div>
            <div>
              <small>Policy denies</small>
              <strong className={denies ? "font-mono text-warning" : "font-mono"}>
                {formatNumber(denies)}
              </strong>
            </div>
            <div>
              <small>Reasons</small>
              <strong className="font-mono">{data.by_reason.length}</strong>
            </div>
            <div>
              <small>Nodes reporting drops</small>
              <strong className="font-mono">
                {data.by_node.filter((n) => n.count > 0).length}
              </strong>
            </div>
          </div>
          <section className="ops-section">
            <div className="panel-heading">
              <div>
                <h2>Drops over time</h2>
                <p>Datapath drops and policy denies per sample</p>
              </div>
              <ChartLegend series={dropSeries} />
            </div>
            <SeriesChart data={data.series} series={dropSeries} format={formatNumber} />
          </section>
          <div className="drop-grid">
            <section className="panel">
              <div className="panel-heading">
                <div>
                  <h2>By reason</h2>
                  <p>Drop reasons reported by the datapath</p>
                </div>
              </div>
              <BarList
                items={[...data.by_reason]
                  .sort((a, b) => b.count - a.count)
                  .map((r) => ({ label: r.reason, value: r.count }))}
              />
            </section>
            <section className="panel">
              <div className="panel-heading">
                <div>
                  <h2>By node</h2>
                  <p>Which agents observed the drops</p>
                </div>
              </div>
              <BarList
                tone="warning"
                items={[...data.by_node]
                  .sort((a, b) => b.count - a.count)
                  .map((r) => ({ label: r.node, value: r.count }))}
              />
            </section>
            <section className="panel">
              <div className="panel-heading">
                <div>
                  <h2>By policy</h2>
                  <p>Policies responsible for denies</p>
                </div>
              </div>
              <BarList
                tone="primary"
                empty="No policy denies in this window."
                items={[...data.by_policy]
                  .sort((a, b) => b.count - a.count)
                  .map((r) => ({ label: r.policy, value: r.count }))}
              />
            </section>
          </div>
          <section className="panel mt-6">
            <div className="panel-heading">
              <h2>
                Recent drops <span className="subtle-badge ml-2">{data.recent.length}</span>
              </h2>
            </div>
            <FlowsTable
              rows={data.recent}
              onSelect={setSelected}
              now={now}
              emptyTitle="No recent drops"
              emptyHint="Nothing was dropped in this window."
            />
          </section>
        </>
      )}

      <section className="panel mt-6">
        <div className="panel-heading">
          <div>
            <h2>
              Network policies{" "}
              {policies.data && (
                <span className="subtle-badge ml-2">{policies.data.policies.length}</span>
              )}
            </h2>
            <p>Policies compiled into the datapath for this scope</p>
          </div>
        </div>
        <QueryError error={policies.error} onRetry={policies.refresh} />
        <div className="table-scroll">
          <table className="data-table">
            <thead>
              <tr>
                <th>Policy</th>
                <th>Kind</th>
                <th>Pod selector</th>
                <th>Types</th>
                <th className="numeric">Ingress rules</th>
                <th className="numeric">Egress rules</th>
                <th className="numeric">Selected pods</th>
              </tr>
            </thead>
            <tbody>
              {(policies.data?.policies ?? []).map((p) => (
                <tr key={`${p.kind}/${p.namespace ?? ""}/${p.name}`} className="static-row">
                  <td className="font-mono">
                    {p.namespace && <span className="text-muted-foreground">{p.namespace}/</span>}
                    {p.name}
                  </td>
                  <td>
                    <span className="subtle-badge">{p.kind}</span>
                  </td>
                  <td className="font-mono text-xs">{p.pod_selector || "(all pods)"}</td>
                  <td>{p.policy_types.join(", ") || "—"}</td>
                  <td className="font-mono numeric">{p.ingress_rules}</td>
                  <td className="font-mono numeric">{p.egress_rules}</td>
                  <td className="font-mono numeric">{p.selected_pods}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {policies.data && !policies.data.policies.length && (
            <EmptyState icon={ShieldCheck} title="No policies">
              No network policies select pods in this scope; traffic is allowed by default.
            </EmptyState>
          )}
          {!policies.data && !policies.error && <Loading />}
        </div>
      </section>
      <FlowDrawer flow={selected} onClose={() => setSelected(null)} />
    </>
  );
}
