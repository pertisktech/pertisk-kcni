import { Boxes } from "lucide-react";
import {
  EmptyState,
  Loading,
  PageHeading,
  QueryError,
  Status,
  UpdatedAt,
} from "@/components/ops/shared";
import { useSession } from "@/components/ops/session";
import { api } from "@/lib/api";
import { flatten, getRecord, readConditions, type Flat } from "@/lib/flatten";
import { usePoll } from "@/hooks/use-poll";
import { usePageTitle } from "@/hooks/use-page-title";

function KeyValues({ rows, empty }: { rows: Flat; empty: string }) {
  if (!rows.length) return <p className="text-muted-foreground text-sm">{empty}</p>;
  return (
    <dl className="kv-list">
      {rows.map(([k, v]) => (
        <div key={k}>
          <dt className="font-mono">{k}</dt>
          <dd className="font-mono">{v}</dd>
        </div>
      ))}
    </dl>
  );
}

export function ClusterPage() {
  usePageTitle("Cluster");
  const { session } = useSession();
  const { data, error, loading, updatedAt, refresh } = usePoll(
    "cluster",
    (signal) => api.cluster(signal),
    15000,
  );
  const kc = data?.kcni_cluster;
  const metadata = getRecord(kc, "metadata");
  const spec = getRecord(kc, "spec");
  const status = getRecord(kc, "status");
  const conditions = readConditions(status);
  const statusRest = status
    ? Object.fromEntries(Object.entries(status).filter(([k]) => k !== "conditions"))
    : undefined;
  const versions = Object.entries(data?.agent_versions ?? {}).sort((a, b) => b[1] - a[1]);

  return (
    <>
      <PageHeading
        title="Cluster"
        description="KcniCluster configuration and status, relay and agent versions. Read-only."
        actions={<UpdatedAt ts={updatedAt} loading={loading} />}
      />
      <QueryError error={error} onRetry={refresh} />
      {!data ? (
        !error && <Loading />
      ) : (
        <>
          <section className="settings-section">
            <div>
              <h2>Relay</h2>
              <p>The API server for this console.</p>
            </div>
            <dl className="kv-list">
              <div>
                <dt>Relay version</dt>
                <dd className="font-mono">{data.relay_version}</dd>
              </div>
              <div>
                <dt>Auth mode</dt>
                <dd>
                  <span className="subtle-badge">{data.auth_mode}</span>
                </dd>
              </div>
              {session?.user && (
                <div>
                  <dt>Signed in as</dt>
                  <dd className="font-mono">{session.user}</dd>
                </div>
              )}
            </dl>
          </section>
          <section className="settings-section">
            <div>
              <h2>Agent versions</h2>
              <p>Node agents grouped by reported version.</p>
            </div>
            {versions.length ? (
              <dl className="kv-list">
                {versions.map(([v, n]) => (
                  <div key={v}>
                    <dt className="font-mono">{v}</dt>
                    <dd>
                      {n} {n === 1 ? "node" : "nodes"}
                      {versions.length > 1 && v === versions[0]?.[0] && (
                        <span className="subtle-badge ml-2">majority</span>
                      )}
                    </dd>
                  </div>
                ))}
              </dl>
            ) : (
              <p className="text-muted-foreground text-sm">No agents reporting.</p>
            )}
          </section>
          {kc === undefined || kc === null ? (
            <section className="settings-section">
              <div>
                <h2>KcniCluster</h2>
                <p>Cluster-wide CNI configuration resource.</p>
              </div>
              <EmptyState icon={Boxes} title="No KcniCluster resource">
                The CRD is not installed or no resource exists; agents use their ConfigMap settings.
              </EmptyState>
            </section>
          ) : (
            <>
              <section className="settings-section">
                <div>
                  <h2>KcniCluster</h2>
                  <p>Resource metadata.</p>
                </div>
                <KeyValues
                  rows={flatten({
                    name: metadata?.["name"],
                    generation: metadata?.["generation"],
                    resourceVersion: metadata?.["resourceVersion"],
                    created: metadata?.["creationTimestamp"],
                  }).filter(([, v]) => v !== "—")}
                  empty="No metadata."
                />
              </section>
              <section className="settings-section">
                <div>
                  <h2>Spec</h2>
                  <p>Desired configuration.</p>
                </div>
                <KeyValues rows={flatten(spec ?? {})} empty="Empty spec (defaults apply)." />
              </section>
              <section className="settings-section">
                <div>
                  <h2>Status</h2>
                  <p>Observed state reported by the operator.</p>
                </div>
                <div>
                  {conditions.length > 0 && (
                    <div className="table-scroll mb-4">
                      <table className="data-table">
                        <thead>
                          <tr>
                            <th>Condition</th>
                            <th>Status</th>
                            <th>Reason</th>
                            <th>Message</th>
                          </tr>
                        </thead>
                        <tbody>
                          {conditions.map((c) => (
                            <tr key={c.type} className="static-row">
                              <td>{c.type}</td>
                              <td>
                                <Status
                                  tone={
                                    c.status === "True"
                                      ? "success"
                                      : c.status === "False"
                                        ? "error"
                                        : "neutral"
                                  }
                                >
                                  {c.status}
                                </Status>
                              </td>
                              <td>{c.reason ?? "—"}</td>
                              <td className="wrap-cell" title={c.lastTransitionTime}>
                                {c.message ?? "—"}
                              </td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  )}
                  <KeyValues rows={flatten(statusRest ?? {})} empty="No status reported." />
                </div>
              </section>
              <section className="settings-section">
                <div>
                  <h2>Raw resource</h2>
                  <p>The full object as returned by the relay.</p>
                </div>
                <details className="raw-json">
                  <summary>Show JSON</summary>
                  <pre className="code-block code-small">{JSON.stringify(kc, null, 2)}</pre>
                </details>
              </section>
            </>
          )}
        </>
      )}
    </>
  );
}
