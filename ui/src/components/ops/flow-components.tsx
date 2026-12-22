import { useEffect, useState } from "react";
import { Link } from "@tanstack/react-router";
import { ArrowRight, Check, ChevronRight, Copy, ListTree } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import type { Flow, Identity } from "@/lib/api-types";
import { formatAbsolute, formatBytes, formatHostPort, formatNumber } from "@/lib/format";
import { flowTranslation, verdictLabel, verdictTone } from "@/lib/flows";
import { identityLabel, identityWorkload } from "@/lib/identity";
import { EmptyState, KindIcon, Status, TimeAgo } from "./shared";

export function VerdictBadge({ flow }: { flow: Pick<Flow, "verdict"> }) {
  return <Status tone={verdictTone(flow.verdict)}>{verdictLabel(flow.verdict)}</Status>;
}

const identityKindIcon: Record<Identity["kind"], string> = {
  pod: "workload",
  service: "service",
  node: "node",
  world: "world",
  host: "host",
  unknown: "unknown",
};

/** Identity label with kind icon; pod identities link to their workload page. */
export function IdentityLabel({ id, link = true }: { id: Identity; link?: boolean }) {
  const label = identityLabel(id);
  const wl = link ? identityWorkload(id) : null;
  return (
    <span className="identity-label" title={`${label} (${id.ip})`}>
      <KindIcon kind={identityKindIcon[id.kind]} size={12} />
      {wl ? (
        <Link
          to="/workloads/$namespace/$name"
          params={wl}
          onClick={(e) => e.stopPropagation()}
          className="identity-link"
        >
          {label}
        </Link>
      ) : (
        <span>{label}</span>
      )}
    </span>
  );
}

export function FlowsTable({
  rows,
  onSelect,
  now,
  emptyTitle = "No flows",
  emptyHint = "No flows match the current filters in this window.",
}: {
  rows: Flow[];
  onSelect: (flow: Flow) => void;
  now?: number;
  emptyTitle?: string;
  emptyHint?: string;
}) {
  return (
    <div className="table-scroll">
      <table className="data-table flows-table">
        <thead>
          <tr>
            <th>Time</th>
            <th>Source</th>
            <th>Destination</th>
            <th>Service</th>
            <th>Port / proto</th>
            <th>Verdict</th>
            <th>Reason</th>
            <th>Observed by</th>
            <th className="numeric">Bytes</th>
            <th>
              <span className="sr-only">Open flow</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((f) => (
            <tr
              key={f.id}
              onClick={() => onSelect(f)}
              className={
                f.verdict === "dropped" || f.verdict === "policy_denied" ? "row-denied" : undefined
              }
            >
              <td className="font-mono text-muted-foreground">
                <TimeAgo ts={f.ts_ms} {...(now !== undefined && { now })} />
              </td>
              <td>
                <IdentityLabel id={f.src_id} />
              </td>
              <td>
                <IdentityLabel id={f.dst_id} />
              </td>
              <td>{f.service ? <IdentityLabel id={f.service} link={false} /> : <Muted />}</td>
              <td className="font-mono">
                {f.dport || "—"}/{f.proto}
              </td>
              <td>
                <VerdictBadge flow={f} />
              </td>
              <td className="text-muted-foreground">{f.reason ?? <Muted />}</td>
              <td className="text-muted-foreground">{f.nodes.join(", ") || <Muted />}</td>
              <td className="font-mono numeric">{formatBytes(f.tx_bytes + f.rx_bytes)}</td>
              <td className="row-chevron">
                <ChevronRight size={14} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {!rows.length && (
        <EmptyState icon={ListTree} title={emptyTitle}>
          {emptyHint}
        </EmptyState>
      )}
    </div>
  );
}

function Muted() {
  return <span className="text-muted-foreground">—</span>;
}

function IdentityDetails({ title, id }: { title: string; id: Identity }) {
  const rows: [string, string | undefined][] = [
    ["Kind", id.kind],
    ["IP", id.ip],
    ["Namespace", id.namespace],
    ["Name", id.name],
    [
      "Workload",
      id.workload ? `${id.workload}${id.workload_kind ? ` (${id.workload_kind})` : ""}` : undefined,
    ],
    ["Node", id.node],
  ];
  return (
    <div className="identity-card">
      <div className="section-heading">
        <h3>{title}</h3>
        <IdentityLabel id={id} />
      </div>
      <dl className="kv-list">
        {rows
          .filter(([, v]) => v)
          .map(([k, v]) => (
            <div key={k}>
              <dt>{k}</dt>
              <dd className="font-mono">{v}</dd>
            </div>
          ))}
      </dl>
    </div>
  );
}

export function FlowDrawer({ flow, onClose }: { flow: Flow | null; onClose: () => void }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => setCopied(false), [flow]);
  const translation = flow ? flowTranslation(flow) : null;
  return (
    <Sheet
      open={Boolean(flow)}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <SheetContent className="trace-drawer w-full sm:max-w-xl overflow-y-auto">
        {flow && (
          <>
            <div className="eyebrow mb-3">Flow details</div>
            <SheetTitle className="flow-title">
              <IdentityLabel id={flow.src_id} />
              <ArrowRight size={14} className="text-muted-foreground" />
              <IdentityLabel id={flow.dst_id} />
            </SheetTitle>
            <SheetDescription title={formatAbsolute(flow.ts_ms)}>
              {formatAbsolute(flow.ts_ms)} · <TimeAgo ts={flow.ts_ms} />
            </SheetDescription>
            <div className="trace-meta">
              <VerdictBadge flow={flow} />
              <Status tone="neutral">{flow.kind}</Status>
              {flow.reply_only && <Status tone="neutral">reply only</Status>}
              {flow.reason && <span className="text-muted-foreground text-sm">{flow.reason}</span>}
            </div>
            <div className="trace-stats">
              <div>
                <small>Source</small>
                <strong>{formatHostPort(flow.src, flow.sport)}</strong>
              </div>
              <div>
                <small>Destination</small>
                <strong>{formatHostPort(flow.dst, flow.dport)}</strong>
              </div>
              <div>
                <small>Protocol</small>
                <strong>
                  {flow.proto} · IPv{flow.family}
                </strong>
              </div>
              <div>
                <small>TCP flags</small>
                <strong>{flow.tcp_flags || "—"}</strong>
              </div>
              <div>
                <small>Packets (tx / rx)</small>
                <strong>
                  {formatNumber(flow.tx_packets)} / {formatNumber(flow.rx_packets)}
                </strong>
              </div>
              <div>
                <small>Bytes (tx / rx)</small>
                <strong>
                  {formatBytes(flow.tx_bytes)} / {formatBytes(flow.rx_bytes)}
                </strong>
              </div>
              <div>
                <small>Hook</small>
                <strong>{flow.hook}</strong>
              </div>
              <div>
                <small>Observed by</small>
                <strong>{flow.nodes.join(", ") || "—"}</strong>
              </div>
            </div>

            {(translation || flow.service) && (
              <div className="drawer-section">
                <h3>Service translation</h3>
                {flow.service && (
                  <p className="text-sm mb-2">
                    <IdentityLabel id={flow.service} link={false} />
                  </p>
                )}
                {translation && <pre className="code-block">{translation}</pre>}
                {flow.orig_src && (
                  <p className="text-muted-foreground text-xs mt-2 font-mono">
                    original source {formatHostPort(flow.orig_src, flow.orig_sport)}
                  </p>
                )}
              </div>
            )}

            {flow.policies && flow.policies.length > 0 && (
              <div className="drawer-section">
                <h3>Policies</h3>
                <ul className="policy-list">
                  {flow.policies.map((p) => (
                    <li key={p} className="font-mono">
                      {p}
                    </li>
                  ))}
                </ul>
              </div>
            )}

            <div className="drawer-section identity-grid">
              <IdentityDetails title="Source identity" id={flow.src_id} />
              <IdentityDetails title="Destination identity" id={flow.dst_id} />
            </div>

            <div className="drawer-section">
              <div className="section-heading">
                <h3>
                  Raw flow{" "}
                  <span className="text-muted-foreground text-xs font-normal font-mono">
                    {flow.id}
                    {flow.request_id ? ` · request ${flow.request_id}` : ""}
                  </span>
                </h3>
                <Button
                  size="icon"
                  variant="ghost"
                  aria-label="Copy flow JSON"
                  onClick={async () => {
                    try {
                      await navigator.clipboard.writeText(JSON.stringify(flow, null, 2));
                      setCopied(true);
                    } catch {
                      /* Clipboard access can be blocked by the browser. */
                    }
                  }}
                >
                  {copied ? <Check /> : <Copy />}
                </Button>
              </div>
              <pre className="code-block code-small">{JSON.stringify(flow, null, 2)}</pre>
            </div>
          </>
        )}
      </SheetContent>
    </Sheet>
  );
}
