import { Fragment, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, Network, Search } from "lucide-react";
import {
  EmptyState,
  Loading,
  PageHeading,
  QueryError,
  Status,
  UpdatedAt,
} from "@/components/ops/shared";
import { useScope } from "@/components/ops/scope";
import { api } from "@/lib/api";
import type { ServiceInfo, ServicePort } from "@/lib/api-types";
import { formatHostPort } from "@/lib/format";
import { usePoll } from "@/hooks/use-poll";
import { usePageTitle } from "@/hooks/use-page-title";

function portLabel(p: ServicePort): string {
  const base = `${p.port}/${p.protocol}`;
  const target = p.target_port && p.target_port !== String(p.port) ? ` → ${p.target_port}` : "";
  const node = p.node_port ? ` · node ${p.node_port}` : "";
  return `${p.name ? `${p.name} ` : ""}${base}${target}${node}`;
}

function IpList({ ips }: { ips: string[] }) {
  if (!ips.length) return <span className="text-muted-foreground">—</span>;
  return (
    <span className="ip-list font-mono">
      {ips.map((ip) => (
        <span key={ip}>{ip}</span>
      ))}
    </span>
  );
}

function BackendRows({ svc }: { svc: ServiceInfo }) {
  return (
    <tr className="expanded-row">
      <td colSpan={9}>
        <div className="backend-detail">
          {svc.selector && Object.keys(svc.selector).length > 0 && (
            <p className="text-muted-foreground text-xs mb-3">
              Selector{" "}
              <span className="font-mono">
                {Object.entries(svc.selector)
                  .map(([k, v]) => `${k}=${v}`)
                  .join(", ")}
              </span>
            </p>
          )}
          {svc.backends.length ? (
            <table className="data-table nested">
              <thead>
                <tr>
                  <th>Backend</th>
                  <th>Pod</th>
                  <th>Node</th>
                  <th>State</th>
                </tr>
              </thead>
              <tbody>
                {svc.backends.map((b) => (
                  <tr key={`${b.ip}:${b.port ?? ""}`} className="static-row">
                    <td className="font-mono">{formatHostPort(b.ip, b.port)}</td>
                    <td className="font-mono">{b.pod ?? "—"}</td>
                    <td>{b.node ?? "—"}</td>
                    <td>
                      <Status tone={b.ready ? "success" : "warning"}>
                        {b.ready ? "Ready" : "Not ready"}
                      </Status>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <p className="text-muted-foreground text-sm">No backends.</p>
          )}
        </div>
      </td>
    </tr>
  );
}

export function ServicesPage() {
  usePageTitle("Services");
  const { namespace } = useScope();
  const [query, setQuery] = useState("");
  const [type, setType] = useState("");
  const [open, setOpen] = useState<Set<string>>(new Set());
  const { data, error, loading, updatedAt, refresh } = usePoll(`services:${namespace}`, (signal) =>
    api.services(namespace, signal),
  );
  const services = useMemo(() => data?.services ?? [], [data]);
  const types = [...new Set(services.map((s) => s.type))].sort();
  const rows = services
    .filter((s) => !type || s.type === type)
    .filter((s) =>
      [s.namespace, s.name, ...s.cluster_ips, ...s.external_ips, ...s.lb_ips]
        .join(" ")
        .toLowerCase()
        .includes(query.trim().toLowerCase()),
    )
    .sort((a, b) => `${a.namespace}/${a.name}`.localeCompare(`${b.namespace}/${b.name}`));

  const toggle = (key: string) =>
    setOpen((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });

  const readyBackends = services.reduce((n, s) => n + s.backends.filter((b) => b.ready).length, 0);
  const noBackends = services.filter(
    (s) => s.backends.length && !s.backends.some((b) => b.ready),
  ).length;

  return (
    <>
      <PageHeading
        title="Services"
        description="Kubernetes Services programmed into the datapath, with backends and L2 announcements."
        actions={<UpdatedAt ts={updatedAt} loading={loading} />}
      />
      <QueryError error={error} onRetry={refresh} />
      {!data ? (
        !error && <Loading />
      ) : (
        <>
          <div className="ops-summary mb-6">
            <div>
              <small>Services</small>
              <strong className="font-mono">{services.length}</strong>
            </div>
            <div>
              <small>LoadBalancer</small>
              <strong className="font-mono">
                {services.filter((s) => s.type === "LoadBalancer").length}
              </strong>
            </div>
            <div>
              <small>Ready backends</small>
              <strong className="font-mono">{readyBackends}</strong>
            </div>
            <div>
              <small>Without ready backends</small>
              <strong className={noBackends ? "font-mono text-warning" : "font-mono"}>
                {noBackends}
              </strong>
            </div>
          </div>
          <div className="filter-bar">
            <div className="search-input">
              <Search size={15} />
              <input
                placeholder="Search name, namespace or IP…"
                aria-label="Search services"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
              />
            </div>
            <select
              aria-label="Service type"
              value={type}
              onChange={(e) => setType(e.target.value)}
            >
              <option value="">All types</option>
              {types.map((t) => (
                <option key={t}>{t}</option>
              ))}
            </select>
          </div>
          <section className="panel">
            <div className="panel-heading">
              <h2>
                Services <span className="subtle-badge ml-2">{rows.length}</span>
              </h2>
            </div>
            <div className="table-scroll">
              <table className="data-table">
                <thead>
                  <tr>
                    <th>
                      <span className="sr-only">Expand</span>
                    </th>
                    <th>Service</th>
                    <th>Type</th>
                    <th>Cluster IPs</th>
                    <th>External / LB IPs</th>
                    <th>Ports</th>
                    <th>Backends</th>
                    <th>L2 lease</th>
                    <th>Pool</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((s) => {
                    const key = `${s.namespace}/${s.name}`;
                    const ready = s.backends.filter((b) => b.ready).length;
                    const isOpen = open.has(key);
                    return (
                      <Fragment key={key}>
                        <tr onClick={() => toggle(key)} aria-expanded={isOpen}>
                          <td className="row-chevron">
                            {isOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                          </td>
                          <td className="font-mono">
                            <span className="text-muted-foreground">{s.namespace}/</span>
                            {s.name}
                          </td>
                          <td>
                            <span className="subtle-badge">{s.type}</span>
                          </td>
                          <td>
                            <IpList ips={s.cluster_ips} />
                          </td>
                          <td>
                            <IpList ips={[...s.external_ips, ...s.lb_ips]} />
                          </td>
                          <td className="font-mono text-xs">
                            {s.ports.map((p) => (
                              <div key={`${p.port}/${p.protocol}`}>{portLabel(p)}</div>
                            ))}
                          </td>
                          <td>
                            <Status
                              tone={
                                !s.backends.length
                                  ? "neutral"
                                  : ready === s.backends.length
                                    ? "success"
                                    : ready
                                      ? "warning"
                                      : "error"
                              }
                            >
                              {ready}/{s.backends.length}
                            </Status>
                          </td>
                          <td>
                            {s.lease_holder ?? <span className="text-muted-foreground">—</span>}
                          </td>
                          <td>{s.pool ?? <span className="text-muted-foreground">—</span>}</td>
                        </tr>
                        {isOpen && <BackendRows svc={s} />}
                      </Fragment>
                    );
                  })}
                </tbody>
              </table>
              {!rows.length && (
                <EmptyState icon={Network} title="No services">
                  {services.length
                    ? "No services match the filters."
                    : "No services in this scope."}
                </EmptyState>
              )}
            </div>
          </section>
        </>
      )}
    </>
  );
}
