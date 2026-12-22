import { useEffect, useRef } from "react";
import cytoscape, {
  type Core,
  type ElementDefinition,
  type LayoutOptions,
  type StylesheetJson,
} from "cytoscape";
import elk from "cytoscape-elk";
import type { GraphEdge, GraphNode } from "@/lib/api-types";
import {
  edgeLabel,
  edgeWidth,
  healthColor,
  iconDataUri,
  nodeDisplayLabel,
  nodeShapes,
  readPalette,
  verdictColor,
  type GraphPalette,
} from "@/lib/graph-style";

cytoscape.use(elk);

export type GraphSelection = { type: "node"; id: string } | { type: "edge"; id: string } | null;

const layoutOptions = {
  name: "elk",
  fit: true,
  padding: 40,
  animate: false,
  nodeDimensionsIncludeLabels: true,
  elk: {
    algorithm: "layered",
    "elk.direction": "RIGHT",
    "elk.spacing.nodeNode": 36,
    "elk.layered.spacing.nodeNodeBetweenLayers": 110,
    "elk.layered.nodePlacement.strategy": "BRANDES_KOEPF",
    "elk.edgeRouting": "POLYLINE",
  },
} as unknown as LayoutOptions;

function buildStyle(p: GraphPalette): StylesheetJson {
  return [
    {
      selector: "node",
      style: {
        shape: "data(shape)" as never,
        width: 46,
        height: 46,
        "background-color": p.card,
        "background-image": "data(icon)",
        "background-width": "52%",
        "background-height": "52%",
        "background-clip": "none",
        "border-width": 2,
        "border-color": "data(healthColor)",
        label: "data(label)",
        color: p.foreground,
        "font-size": 11,
        "font-family": "Geist Variable, ui-sans-serif, system-ui, sans-serif",
        "text-valign": "bottom",
        "text-halign": "center",
        "text-margin-y": 6,
        "text-wrap": "ellipsis",
        "text-max-width": "140px",
        "text-background-color": p.background,
        "text-background-opacity": 0.75,
        "text-background-padding": "2px",
        "text-background-shape": "roundrectangle",
        "overlay-opacity": 0,
      },
    },
    {
      selector: 'node[kind = "node"]',
      style: { width: 52, height: 40 },
    },
    {
      selector: 'node[kind = "world"]',
      style: { width: 50, height: 50, "border-style": "dashed" },
    },
    {
      selector: 'node[health = "idle"]',
      style: { opacity: 0.7 },
    },
    {
      selector: "node:selected",
      style: {
        "border-width": 3,
        "border-color": p.primary,
        "underlay-color": p.primary,
        "underlay-opacity": 0.18,
        "underlay-padding": 6,
      },
    },
    {
      selector: "edge",
      style: {
        width: "data(width)" as never,
        "line-color": "data(color)",
        "target-arrow-color": "data(color)",
        "target-arrow-shape": "triangle",
        "arrow-scale": 0.9,
        "curve-style": "bezier",
        opacity: 0.85,
        label: "data(label)",
        "font-size": 9,
        "font-family": "Geist Mono Variable, ui-monospace, monospace",
        color: p.muted,
        "text-rotation": "autorotate",
        "text-background-color": p.background,
        "text-background-opacity": 0.85,
        "text-background-padding": "2px",
        "overlay-opacity": 0,
      },
    },
    {
      selector: 'edge[verdict = "forwarded"]',
      style: { opacity: 0.6 },
    },
    {
      selector: "edge:selected",
      style: {
        opacity: 1,
        "underlay-color": p.primary,
        "underlay-opacity": 0.2,
        "underlay-padding": 4,
        color: p.foreground,
      },
    },
    {
      selector: ".faded",
      style: { opacity: 0.15 },
    },
  ];
}

function toElements(nodes: GraphNode[], edges: GraphEdge[], p: GraphPalette): ElementDefinition[] {
  const ids = new Set(nodes.map((n) => n.id));
  const max = Math.max(0, ...edges.map((e) => e.flows_per_s));
  return [
    ...nodes.map((n) => ({
      group: "nodes" as const,
      data: {
        id: n.id,
        kind: n.kind,
        health: n.health,
        label: nodeDisplayLabel(n),
        shape: nodeShapes[n.kind] ?? "ellipse",
        icon: iconDataUri(n.kind, p.muted),
        healthColor: healthColor(n.health, p),
      },
    })),
    ...edges
      .filter((e) => ids.has(e.source) && ids.has(e.target))
      .map((e) => ({
        group: "edges" as const,
        data: {
          id: e.id,
          source: e.source,
          target: e.target,
          verdict: e.verdict,
          color: verdictColor(e.verdict, p),
          width: edgeWidth(e.flows_per_s, max),
          label: edgeLabel(e),
        },
      })),
  ];
}

/** Structural signature: node ids + edge endpoints. A change triggers re-layout. */
function signature(nodes: GraphNode[], edges: GraphEdge[]): string {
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

export function ServiceGraph({
  nodes,
  edges,
  theme,
  selection,
  onSelect,
  layoutNonce,
  fitNonce,
}: {
  nodes: GraphNode[];
  edges: GraphEdge[];
  theme: "dark" | "light";
  selection: GraphSelection;
  onSelect: (selection: GraphSelection) => void;
  layoutNonce: number;
  fitNonce: number;
}) {
  const containerRef = useRef<HTMLDivElement>(null);
  const cyRef = useRef<Core | null>(null);
  const paletteRef = useRef<GraphPalette>(readPalette(theme));
  const sigRef = useRef("");
  const onSelectRef = useRef(onSelect);
  onSelectRef.current = onSelect;

  useEffect(() => {
    if (!containerRef.current) return;
    const cy = cytoscape({
      container: containerRef.current,
      style: buildStyle(paletteRef.current),
      minZoom: 0.15,
      maxZoom: 3,
      wheelSensitivity: 0.25,
      boxSelectionEnabled: false,
      selectionType: "single",
    });
    cy.on("tap", "node", (e) => onSelectRef.current({ type: "node", id: e.target.id() }));
    cy.on("tap", "edge", (e) => onSelectRef.current({ type: "edge", id: e.target.id() }));
    cy.on("tap", (e) => {
      if (e.target === cy) onSelectRef.current(null);
    });
    cyRef.current = cy;
    // Cytoscape caches its viewport size; the side panel changes it.
    const observer =
      typeof ResizeObserver === "undefined"
        ? null
        : new ResizeObserver(() => {
            cy.resize();
            const selected = cy.$(":selected");
            if (selected.empty()) return;
            const bb = selected.renderedBoundingBox();
            if (bb.x1 < 0 || bb.y1 < 0 || bb.x2 > cy.width() || bb.y2 > cy.height()) {
              cy.animate({ center: { eles: selected }, duration: 200 });
            }
          });
    observer?.observe(containerRef.current);
    return () => {
      observer?.disconnect();
      cy.destroy();
      cyRef.current = null;
      sigRef.current = "";
    };
  }, []);

  // Sync elements; keep positions unless the structure changed.
  useEffect(() => {
    const cy = cyRef.current;
    if (!cy) return;
    const elements = toElements(nodes, edges, paletteRef.current);
    const sig = signature(nodes, edges);
    cy.batch(() => {
      const wanted = new Set(elements.map((el) => String(el.data.id)));
      cy.elements().forEach((el) => {
        if (!wanted.has(el.id())) el.remove();
      });
      for (const el of elements) {
        const existing = cy.getElementById(String(el.data.id));
        if (existing.nonempty()) existing.data(el.data);
        else cy.add(el);
      }
    });
    if (sig !== sigRef.current) {
      sigRef.current = sig;
      if (cy.nodes().nonempty()) cy.layout(layoutOptions).run();
    }
  }, [nodes, edges]);

  // Theme: resolve colours after the provider has switched the root class.
  useEffect(() => {
    const id = requestAnimationFrame(() => {
      const cy = cyRef.current;
      if (!cy) return;
      paletteRef.current = readPalette(theme);
      cy.style(buildStyle(paletteRef.current));
      const p = paletteRef.current;
      cy.batch(() => {
        cy.nodes().forEach((n) => {
          n.data("icon", iconDataUri(n.data("kind"), p.muted));
          n.data("healthColor", healthColor(n.data("health"), p));
        });
        cy.edges().forEach((e) => {
          e.data("color", verdictColor(e.data("verdict"), p));
        });
      });
    });
    return () => cancelAnimationFrame(id);
  }, [theme]);

  useEffect(() => {
    const cy = cyRef.current;
    if (!cy || layoutNonce === 0 || cy.nodes().empty()) return;
    cy.layout(layoutOptions).run();
  }, [layoutNonce]);

  useEffect(() => {
    const cy = cyRef.current;
    if (!cy || fitNonce === 0) return;
    cy.animate({ fit: { eles: cy.elements(), padding: 40 }, duration: 250 });
  }, [fitNonce]);

  // Reflect external selection and fade unrelated elements.
  useEffect(() => {
    const cy = cyRef.current;
    if (!cy) return;
    cy.batch(() => {
      cy.elements().unselect().removeClass("faded");
      if (!selection) return;
      const el = cy.getElementById(selection.id);
      if (el.empty()) return;
      el.select();
      const keep =
        selection.type === "node" ? el.closedNeighborhood() : el.union(el.connectedNodes());
      cy.elements().difference(keep).addClass("faded");
    });
  }, [selection, nodes, edges]);

  return <div ref={containerRef} className="service-graph" data-testid="service-graph" />;
}
