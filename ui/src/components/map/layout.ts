import ELK from "elkjs/lib/elk.bundled.js";
import type { GraphEdge, GraphNode } from "@/lib/api-types";
import type { Point } from "@/lib/graph-style";
import { NODE_HEIGHT, NODE_WIDTH } from "./diagram-models";

const elk = new ELK();

/** Layered left-to-right placement; returns top-left positions keyed by graph node id. */
export async function layoutGraph(
  nodes: GraphNode[],
  edges: GraphEdge[],
): Promise<Map<string, Point>> {
  const ids = new Set(nodes.map((n) => n.id));
  const result = await elk.layout({
    id: "root",
    layoutOptions: {
      "elk.algorithm": "layered",
      "elk.direction": "RIGHT",
      "elk.spacing.nodeNode": "28",
      "elk.layered.spacing.nodeNodeBetweenLayers": "120",
      "elk.layered.nodePlacement.strategy": "BRANDES_KOEPF",
      "elk.layered.crossingMinimization.strategy": "LAYER_SWEEP",
      "elk.separateConnectedComponents": "true",
      "elk.spacing.componentComponent": "60",
    },
    children: nodes.map((n) => ({ id: n.id, width: NODE_WIDTH, height: NODE_HEIGHT })),
    edges: edges
      .filter((e) => e.source !== e.target && ids.has(e.source) && ids.has(e.target))
      .map((e) => ({ id: e.id, sources: [e.source], targets: [e.target] })),
  });
  return new Map((result.children ?? []).map((c) => [c.id, { x: c.x ?? 0, y: c.y ?? 0 }]));
}
