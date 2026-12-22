import type { EdgeVerdict, GraphEdge, GraphNode, GraphNodeKind, Health } from "./api-types";
import { formatRate } from "./format";

/** Lucide icon bodies (ISC) for node kinds, drawn on a 24×24 grid. */
const iconBodies: Record<GraphNodeKind, string> = {
  workload:
    '<path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/>',
  service:
    '<rect x="16" y="16" width="6" height="6" rx="1"/><rect x="2" y="16" width="6" height="6" rx="1"/><rect x="9" y="2" width="6" height="6" rx="1"/><path d="M5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3"/><path d="M12 12V8"/>',
  node: '<rect width="20" height="8" x="2" y="2" rx="2"/><rect width="20" height="8" x="2" y="14" rx="2"/><path d="M6 6h.01"/><path d="M6 18h.01"/>',
  world:
    '<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>',
  host: '<rect width="20" height="14" x="2" y="3" rx="2"/><path d="M8 21h8"/><path d="M12 17v4"/>',
  unknown:
    '<circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/>',
};

export function iconDataUri(kind: GraphNodeKind, color: string): string {
  const body = iconBodies[kind] ?? iconBodies.unknown;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="${color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

export interface GraphPalette {
  background: string;
  card: string;
  foreground: string;
  muted: string;
  border: string;
  subtle: string;
  primary: string;
  success: string;
  warning: string;
  destructive: string;
}

const fallbackDark: GraphPalette = {
  background: "#16181d",
  card: "#1c1e24",
  foreground: "#e6e7eb",
  muted: "#8b8f9a",
  border: "#383b44",
  subtle: "#5b5f6b",
  primary: "#9a6cf0",
  success: "#43c59e",
  warning: "#e0b04e",
  destructive: "#ef5f5f",
};

const fallbackLight: GraphPalette = {
  background: "#f6f6f9",
  card: "#ffffff",
  foreground: "#2b2d35",
  muted: "#626672",
  border: "#d6d7de",
  subtle: "#8d909a",
  primary: "#6b3fd6",
  success: "#1f7d62",
  warning: "#8a6413",
  destructive: "#bf2f2f",
};

/**
 * Resolves a CSS custom property to an `rgb()` string Cytoscape understands.
 * The theme uses oklch(), which the canvas renderer cannot parse, so the
 * colour is painted onto a 1×1 canvas and read back.
 */
function resolveVar(name: string, ctx: CanvasRenderingContext2D | null): string | null {
  if (!ctx) return null;
  const raw = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  if (!raw) return null;
  ctx.clearRect(0, 0, 1, 1);
  ctx.fillStyle = "#000";
  ctx.fillStyle = raw;
  ctx.fillRect(0, 0, 1, 1);
  const data = ctx.getImageData(0, 0, 1, 1).data;
  const [r = 0, g = 0, b = 0] = data;
  return `rgb(${r}, ${g}, ${b})`;
}

export function readPalette(theme: "dark" | "light"): GraphPalette {
  const fallback = theme === "light" ? fallbackLight : fallbackDark;
  let ctx: CanvasRenderingContext2D | null = null;
  try {
    ctx = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  } catch {
    ctx = null;
  }
  const pick = (name: string, key: keyof GraphPalette) => resolveVar(name, ctx) ?? fallback[key];
  return {
    background: pick("--background", "background"),
    card: pick("--card", "card"),
    foreground: pick("--foreground", "foreground"),
    muted: pick("--muted-foreground", "muted"),
    border: pick("--border", "border"),
    subtle: pick("--subtle", "subtle"),
    primary: pick("--primary", "primary"),
    success: pick("--success", "success"),
    warning: pick("--warning", "warning"),
    destructive: pick("--destructive", "destructive"),
  };
}

export function healthColor(health: Health, p: GraphPalette): string {
  switch (health) {
    case "healthy":
      return p.success;
    case "degraded":
      return p.warning;
    case "failing":
      return p.destructive;
    default:
      return p.subtle;
  }
}

export function verdictColor(verdict: EdgeVerdict, p: GraphPalette): string {
  switch (verdict) {
    case "denied":
      return p.destructive;
    case "mixed":
      return p.warning;
    default:
      return p.success;
  }
}

/** Edge width 1.5–8px on a log scale of flows/s relative to the busiest edge. */
export function edgeWidth(flowsPerS: number, maxFlowsPerS: number): number {
  if (!(flowsPerS > 0) || !(maxFlowsPerS > 0)) return 1.5;
  const t = Math.log1p(flowsPerS) / Math.log1p(maxFlowsPerS);
  return Math.round((1.5 + Math.min(1, t) * 6.5) * 10) / 10;
}

export function edgeLabel(edge: GraphEdge): string {
  return `${formatRate(edge.flows_per_s)}/s`;
}

export const nodeShapes: Record<GraphNodeKind, string> = {
  workload: "round-rectangle",
  service: "round-hexagon",
  node: "round-rectangle",
  world: "ellipse",
  host: "round-diamond",
  unknown: "ellipse",
};

export function nodeDisplayLabel(node: GraphNode): string {
  return node.label || node.name || node.id;
}
