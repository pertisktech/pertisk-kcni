import { useEffect, useRef, useState, type PointerEvent } from "react";
import { CanvasWidget, SelectionBoxLayerFactory } from "@projectstorm/react-canvas-core";
import {
  DefaultDiagramState,
  DiagramEngine,
  DiagramModel,
  LinkLayerFactory,
  NodeLayerFactory,
} from "@projectstorm/react-diagrams-core";
import type { GraphEdge, GraphNode } from "@/lib/api-types";
import { edgeWidth, graphSignature } from "@/lib/graph-style";
import {
  NODE_HEIGHT,
  NODE_WIDTH,
  ServiceLinkModel,
  ServiceNodeModel,
  linkModelId,
  nodeModelId,
  type ViewState,
} from "./diagram-models";
import { ServiceLinkFactory, ServiceNodeFactory } from "./diagram-factories";
import { layoutGraph } from "./layout";

export type GraphSelection = { type: "node"; id: string } | { type: "edge"; id: string } | null;

const FIT = { margin: 48, maxZoom: 1.25 };
/** Pointer travel below this many pixels is a click, not a drag or pan. */
const CLICK_SLOP = 4;

function createDiagramEngine() {
  const engine = new DiagramEngine({ registerDefaultDeleteItemsAction: false });
  const layers = engine.getLayerFactories();
  // The core layer factories are typed against their concrete layer models.
  type LayerFactory = Parameters<typeof layers.registerFactory>[0];
  layers.registerFactory(new NodeLayerFactory() as unknown as LayerFactory);
  layers.registerFactory(new LinkLayerFactory() as unknown as LayerFactory);
  layers.registerFactory(new SelectionBoxLayerFactory());
  engine.getNodeFactories().registerFactory(new ServiceNodeFactory());
  engine.getLinkFactories().registerFactory(new ServiceLinkFactory());
  engine.getStateMachine().pushState(new DefaultDiagramState());
  engine.setModel(new DiagramModel());
  return engine;
}

function setView(target: { view: ViewState }, selected: boolean, faded: boolean) {
  target.view = { selected, faded };
}

export function ServiceGraph({
  nodes,
  edges,
  selection,
  onSelect,
  layoutNonce,
  fitNonce,
}: {
  nodes: GraphNode[];
  edges: GraphEdge[];
  selection: GraphSelection;
  onSelect: (selection: GraphSelection) => void;
  layoutNonce: number;
  fitNonce: number;
}) {
  const [engine] = useState(createDiagramEngine);
  const canvasRef = useRef<HTMLDivElement>(null);
  const nodeModels = useRef(new Map<string, ServiceNodeModel>());
  const linkModels = useRef(new Map<string, ServiceLinkModel>());
  const sigRef = useRef("");
  const layoutRun = useRef(0);
  const pointerDown = useRef<{ x: number; y: number } | null>(null);

  const pendingFit = useRef(false);

  const fit = () => {
    if (!nodeModels.current.size) return;
    const el = canvasRef.current;
    if (!el || el.clientWidth === 0 || el.clientHeight === 0) {
      pendingFit.current = true;
      return;
    }
    pendingFit.current = false;
    // DiagramEngine.zoomToFitNodes adds the margin unscaled and drifts right.
    let [minX, minY, maxX, maxY] = [Infinity, Infinity, -Infinity, -Infinity];
    nodeModels.current.forEach((n) => {
      minX = Math.min(minX, n.getX());
      minY = Math.min(minY, n.getY());
      maxX = Math.max(maxX, n.getX() + NODE_WIDTH);
      maxY = Math.max(maxY, n.getY() + NODE_HEIGHT);
    });
    const width = el.clientWidth - FIT.margin * 2;
    const height = el.clientHeight - FIT.margin * 2;
    const zoom = Math.max(
      0.05,
      Math.min(width / (maxX - minX), height / (maxY - minY), FIT.maxZoom),
    );
    const model = engine.getModel();
    model.setZoomLevel(zoom * 100);
    model.setOffset(
      (el.clientWidth - (maxX - minX) * zoom) / 2 - minX * zoom,
      (el.clientHeight - (maxY - minY) * zoom) / 2 - minY * zoom,
    );
    engine.repaintCanvas();
  };

  const relayout = async () => {
    const run = ++layoutRun.current;
    const positions = await layoutGraph(nodes, edges);
    if (run !== layoutRun.current) return;
    for (const [id, p] of positions) nodeModels.current.get(id)?.setPosition(p.x, p.y);
    engine.repaintCanvas();
    requestAnimationFrame(fit);
  };

  const applySelection = () => {
    const nodeMap = nodeModels.current;
    const linkMap = linkModels.current;
    if (!selection) {
      nodeMap.forEach((n) => setView(n, false, false));
      linkMap.forEach((l) => setView(l, false, false));
      return;
    }
    const keepNodes = new Set<string>();
    const keepLinks = new Set<string>();
    if (selection.type === "node") {
      keepNodes.add(selection.id);
      linkMap.forEach((l, id) => {
        if (l.graph.source === selection.id || l.graph.target === selection.id) {
          keepLinks.add(id);
          keepNodes.add(l.graph.source).add(l.graph.target);
        }
      });
    } else {
      const link = linkMap.get(selection.id);
      if (link) {
        keepLinks.add(selection.id);
        keepNodes.add(link.graph.source).add(link.graph.target);
      }
    }
    nodeMap.forEach((n, id) =>
      setView(n, selection.type === "node" && id === selection.id, !keepNodes.has(id)),
    );
    linkMap.forEach((l, id) =>
      setView(l, selection.type === "edge" && id === selection.id, !keepLinks.has(id)),
    );
  };

  // Sync models with the latest graph; keep positions unless the structure changed.
  useEffect(() => {
    const model = engine.getModel();
    const nodeMap = nodeModels.current;
    const linkMap = linkModels.current;
    const wantedNodes = new Set(nodes.map((n) => n.id));
    const valid = edges.filter(
      (e) => e.source !== e.target && wantedNodes.has(e.source) && wantedNodes.has(e.target),
    );
    const wantedLinks = new Map(valid.map((e) => [e.id, e]));

    linkMap.forEach((link, id) => {
      const next = wantedLinks.get(id);
      if (!next || next.source !== link.graph.source || next.target !== link.graph.target) {
        model.removeLink(link);
        linkMap.delete(id);
      }
    });
    nodeMap.forEach((node, id) => {
      if (!wantedNodes.has(id)) {
        model.removeNode(node);
        nodeMap.delete(id);
      }
    });
    for (const n of nodes) {
      const existing = nodeMap.get(n.id);
      if (existing) {
        existing.graph = n;
      } else {
        const node = new ServiceNodeModel(n);
        nodeMap.set(n.id, node);
        model.addNode(node);
      }
    }
    const max = Math.max(0, ...valid.map((e) => e.bytes_per_s));
    for (const e of valid) {
      const width = edgeWidth(e.bytes_per_s, max);
      const existing = linkMap.get(e.id);
      if (existing) {
        existing.graph = e;
        existing.width = width;
        continue;
      }
      const source = nodeMap.get(e.source);
      const target = nodeMap.get(e.target);
      if (!source || !target) continue;
      const link = new ServiceLinkModel(e, width);
      link.setSourcePort(source.outPort);
      link.setTargetPort(target.inPort);
      linkMap.set(e.id, link);
      model.addLink(link);
    }
    applySelection();

    const sig = graphSignature(nodes, valid);
    if (sig !== sigRef.current) {
      sigRef.current = sig;
      if (nodes.length) void relayout();
    }
    engine.repaintCanvas();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [nodes, edges]);

  useEffect(() => {
    applySelection();
    engine.repaintCanvas();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selection]);

  useEffect(() => {
    if (layoutNonce > 0 && nodes.length) void relayout();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [layoutNonce]);

  useEffect(() => {
    if (fitNonce > 0) fit();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fitNonce]);

  // A fit requested while the canvas had no size (hidden or still mounting) runs once it does.
  useEffect(() => {
    const el = canvasRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      if (pendingFit.current) fit();
    });
    observer.observe(el);
    return () => observer.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // The dotted grid follows pan and zoom.
  useEffect(() => {
    const model = engine.getModel();
    const sync = () => {
      const el = canvasRef.current;
      if (!el) return;
      const zoom = model.getZoomLevel() / 100;
      el.style.setProperty("--grid-size", `${24 * zoom}px`);
      el.style.setProperty("--grid-x", `${model.getOffsetX()}px`);
      el.style.setProperty("--grid-y", `${model.getOffsetY()}px`);
    };
    sync();
    const handle = model.registerListener({ offsetUpdated: sync, zoomUpdated: sync });
    return () => handle.deregister();
  }, [engine]);

  // Selection is ours: a click without drag picks the entity under the pointer.
  const onPointerDown = (e: PointerEvent) => {
    pointerDown.current = { x: e.clientX, y: e.clientY };
  };
  const onPointerUp = (e: PointerEvent) => {
    const start = pointerDown.current;
    pointerDown.current = null;
    if (!start || Math.hypot(e.clientX - start.x, e.clientY - start.y) > CLICK_SLOP) return;
    const target = e.target as Element;
    const link = target.closest("[data-linkid]")?.getAttribute("data-linkid");
    const node = target.closest(".node[data-nodeid]")?.getAttribute("data-nodeid");
    const strip = (id: string, prefix: string) => id.slice(prefix.length);
    if (link) onSelect({ type: "edge", id: strip(link, linkModelId("")) });
    else if (node) onSelect({ type: "node", id: strip(node, nodeModelId("")) });
    else onSelect(null);
  };

  return (
    <div
      ref={canvasRef}
      className="service-graph"
      data-testid="service-graph"
      onPointerDown={onPointerDown}
      onPointerUp={onPointerUp}
    >
      <CanvasWidget engine={engine} className="service-graph-canvas" />
    </div>
  );
}
