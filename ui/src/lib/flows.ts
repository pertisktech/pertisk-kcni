import type { Flow, FlowVerdict } from "./api-types";
import type { FlowQuery } from "./api";
import { formatAbsolute, formatHostPort } from "./format";
import { identityLabel } from "./identity";

export const MAX_FLOW_ROWS = 2000;

export interface FlowFilters {
  namespace: string;
  verdict: string;
  kind: string;
  proto: string;
  port: string;
  q: string;
}

export const emptyFlowFilters: FlowFilters = {
  namespace: "",
  verdict: "",
  kind: "",
  proto: "",
  port: "",
  q: "",
};

/** Flows page filters kept in the URL so views can be linked (namespace lives in the global scope). */
export interface FlowSearch {
  verdict?: string;
  kind?: string;
  proto?: string;
  port?: string;
  q?: string;
  src?: string;
  dst?: string;
}

export const flowSearchKeys = ["verdict", "kind", "proto", "port", "q", "src", "dst"] as const;

export function parseFlowSearch(search: Record<string, unknown>): FlowSearch {
  const out: FlowSearch = {};
  for (const key of flowSearchKeys) {
    const value = search[key];
    if (typeof value === "string" && value) out[key] = value;
    else if (typeof value === "number") out[key] = String(value);
  }
  return out;
}

export const verdictOptions: { value: FlowVerdict; label: string }[] = [
  { value: "forwarded", label: "Forwarded" },
  { value: "translated", label: "Translated" },
  { value: "dropped", label: "Dropped" },
  { value: "policy_denied", label: "Policy denied" },
];

export function verdictLabel(verdict: FlowVerdict | string): string {
  return verdictOptions.find((v) => v.value === verdict)?.label ?? verdict;
}

export type Tone = "success" | "warning" | "error" | "neutral";

export function verdictTone(verdict: FlowVerdict | string): Tone {
  switch (verdict) {
    case "forwarded":
      return "success";
    case "translated":
      return "neutral";
    case "dropped":
    case "policy_denied":
      return "error";
    default:
      return "neutral";
  }
}

/** Filters → relay query params, dropping empty values. */
export function flowFiltersToQuery(filters: FlowFilters, extra: FlowQuery = {}): FlowQuery {
  const query: FlowQuery = { ...extra };
  if (filters.namespace) query.namespace = filters.namespace;
  if (filters.verdict) query.verdict = filters.verdict;
  if (filters.kind) query.kind = filters.kind;
  if (filters.proto) query.proto = filters.proto;
  if (filters.port.trim()) query.port = filters.port.trim();
  if (filters.q.trim()) query.q = filters.q.trim();
  return query;
}

/** Text the free-text filter searches. */
export function flowSearchText(flow: Flow): string {
  return [
    identityLabel(flow.src_id),
    identityLabel(flow.dst_id),
    flow.service ? identityLabel(flow.service) : "",
    flow.src,
    flow.dst,
    flow.orig_dst ?? "",
    flow.src_id.name ?? "",
    flow.dst_id.name ?? "",
    flow.reason ?? "",
    flow.hook,
    flow.nodes.join(" "),
    (flow.policies ?? []).join(" "),
    flow.request_id ?? "",
  ]
    .join(" ")
    .toLowerCase();
}

/**
 * Client-side check mirroring the relay's filters, applied to streamed flows so
 * the live table never shows rows the current filters exclude.
 */
export function matchesFlowFilters(flow: Flow, filters: FlowFilters): boolean {
  if (filters.namespace) {
    const ns = filters.namespace;
    if (
      flow.src_id.namespace !== ns &&
      flow.dst_id.namespace !== ns &&
      flow.service?.namespace !== ns
    ) {
      return false;
    }
  }
  if (filters.verdict && flow.verdict !== filters.verdict) return false;
  if (filters.kind && flow.kind !== filters.kind) return false;
  if (filters.proto && flow.proto.toLowerCase() !== filters.proto.toLowerCase()) return false;
  const port = filters.port.trim();
  if (port) {
    const n = Number(port);
    if (!Number.isFinite(n) || (flow.dport !== n && flow.sport !== n && flow.orig_dport !== n)) {
      return false;
    }
  }
  const q = filters.q.trim().toLowerCase();
  if (q && !flowSearchText(flow).includes(q)) return false;
  return true;
}

/** Prepends `incoming` (any order) to `existing` (newest first), deduped by id and capped. */
export function mergeFlows(existing: Flow[], incoming: Flow[], cap = MAX_FLOW_ROWS): Flow[] {
  if (!incoming.length) return existing.length > cap ? existing.slice(0, cap) : existing;
  const seen = new Set<string>();
  const fresh = [...incoming].sort((a, b) => b.ts_ms - a.ts_ms);
  const out: Flow[] = [];
  for (const flow of [...fresh, ...existing]) {
    if (seen.has(flow.id)) continue;
    seen.add(flow.id);
    out.push(flow);
    if (out.length >= cap) break;
  }
  return out;
}

/** Translated destination description: `orig_dst:orig_dport → dst:dport`, or null. */
export function flowTranslation(flow: Flow): string | null {
  if (!flow.orig_dst) return null;
  const from = formatHostPort(flow.orig_dst, flow.orig_dport);
  const to = formatHostPort(flow.dst, flow.dport);
  return from === to ? null : `${from} → ${to}`;
}

function csvCell(value: string | number | boolean | undefined | null): string {
  const text = value === undefined || value === null ? "" : String(value);
  return /[",\n\r]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text;
}

export const flowCsvHeader = [
  "time",
  "id",
  "kind",
  "verdict",
  "reason",
  "source",
  "src",
  "sport",
  "destination",
  "dst",
  "dport",
  "orig_dst",
  "orig_dport",
  "service",
  "proto",
  "tcp_flags",
  "hook",
  "nodes",
  "tx_packets",
  "tx_bytes",
  "rx_packets",
  "rx_bytes",
  "policies",
  "request_id",
];

export function flowsToCsv(flows: Flow[]): string {
  const rows = flows.map((f) => [
    formatAbsolute(f.ts_ms),
    f.id,
    f.kind,
    f.verdict,
    f.reason,
    identityLabel(f.src_id),
    f.src,
    f.sport,
    identityLabel(f.dst_id),
    f.dst,
    f.dport,
    f.orig_dst,
    f.orig_dport,
    f.service ? identityLabel(f.service) : "",
    f.proto,
    f.tcp_flags,
    f.hook,
    f.nodes.join(" "),
    f.tx_packets,
    f.tx_bytes,
    f.rx_packets,
    f.rx_bytes,
    (f.policies ?? []).join(" "),
    f.request_id,
  ]);
  return [flowCsvHeader, ...rows].map((r) => r.map(csvCell).join(",")).join("\n") + "\n";
}

export function downloadText(filename: string, text: string, type = "text/csv;charset=utf-8") {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
