import type { GraphEdge, GraphNode } from "./api-types";
import { formatBytesRate } from "./format";

/** Edge width 1.5–8px on a log scale of throughput relative to the busiest edge. */
export function edgeWidth(bytesPerS: number, maxBytesPerS: number): number {
  if (!(bytesPerS > 0) || !(maxBytesPerS > 0)) return 1.5;
  const t = Math.log1p(bytesPerS) / Math.log1p(maxBytesPerS);
  return Math.round((1.5 + Math.min(1, t) * 6.5) * 10) / 10;
}

export function edgeLabel(edge: GraphEdge): string {
  return formatBytesRate(edge.bytes_per_s);
}

export function nodeDisplayLabel(node: GraphNode): string {
  return node.label || node.name || node.id;
}

/** Structural signature: node ids + edge endpoints. A change triggers re-layout. */
export function graphSignature(nodes: GraphNode[], edges: GraphEdge[]): string {
  return [
    nodes
      .map((n) => n.id)
      .sort()
      .join(","),
    edges
      .map((e) => `${e.source}>${e.target}`)
      .sort()
      .join(","),
  ].join("|");
}

export interface Point {
  x: number;
  y: number;
}

export interface LinkGeometry {
  /** SVG path data for a horizontal cubic Bézier from source to target. */
  path: string;
  /** Point halfway along the curve, for the rate label. */
  mid: Point;
  /** Direction of travel at the target, in radians, for the arrowhead. */
  angle: number;
}

/**
 * Curves leave the source's right port and enter the target's left port
 * horizontally, so links read left to right like the layered layout.
 */
export function linkGeometry(from: Point, to: Point): LinkGeometry {
  const bend = Math.max(40, Math.abs(to.x - from.x) / 2);
  const c1 = { x: from.x + bend, y: from.y };
  const c2 = { x: to.x - bend, y: to.y };
  const mid = {
    x: 0.125 * from.x + 0.375 * c1.x + 0.375 * c2.x + 0.125 * to.x,
    y: 0.125 * from.y + 0.375 * c1.y + 0.375 * c2.y + 0.125 * to.y,
  };
  const r = (n: number) => Math.round(n * 10) / 10;
  return {
    path: `M${r(from.x)},${r(from.y)} C${r(c1.x)},${r(c1.y)} ${r(c2.x)},${r(c2.y)} ${r(to.x)},${r(to.y)}`,
    mid,
    angle: Math.atan2(to.y - c2.y, to.x - c2.x),
  };
}
