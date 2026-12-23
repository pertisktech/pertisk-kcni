import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ServiceGraph } from "@/components/map/service-graph";
import type { GraphEdge, GraphNode } from "@/lib/api-types";
import { edgeWidth, graphSignature, linkGeometry } from "@/lib/graph-style";

const node = (id: string, label: string): GraphNode => ({
  id,
  kind: "workload",
  namespace: "shop",
  name: label,
  label,
  workload_kind: "Deployment",
  health: "healthy",
  flows_per_s: 1,
  bytes_per_s: 100,
  drops: 0,
});

const edge = (source: string, target: string): GraphEdge => ({
  id: `${source}>${target}`,
  source,
  target,
  flows: 10,
  flows_per_s: 2.5,
  bytes: 1000,
  bytes_per_s: 50,
  packets: 20,
  drops: 0,
  policy_denies: 0,
  rsts: 0,
  drop_ratio: 0,
  verdict: "forwarded",
  protocols: ["TCP"],
  ports: [80],
});

describe("graph style helpers", () => {
  it("scales edge width logarithmically within bounds", () => {
    expect(edgeWidth(0, 10)).toBe(1.5);
    expect(edgeWidth(10, 10)).toBe(8);
    expect(edgeWidth(1, 1000)).toBeGreaterThan(1.5);
    expect(edgeWidth(1, 1000)).toBeLessThan(8);
  });

  it("ignores ordering in the structural signature", () => {
    const a = [node("a", "A"), node("b", "B")];
    expect(graphSignature(a, [edge("a", "b")])).toBe(
      graphSignature([...a].reverse(), [edge("a", "b")]),
    );
    expect(graphSignature(a, [edge("a", "b")])).not.toBe(graphSignature(a, [edge("b", "a")]));
  });

  it("curves horizontally between ports", () => {
    const g = linkGeometry({ x: 0, y: 0 }, { x: 200, y: 100 });
    expect(g.path).toBe("M0,0 C100,0 100,100 200,100");
    expect(g.mid).toEqual({ x: 100, y: 50 });
    expect(g.angle).toBeCloseTo(0);
  });
});

describe("ServiceGraph", () => {
  it("renders nodes and reports clicks as selections", async () => {
    const onSelect = vi.fn();
    const { container } = render(
      <ServiceGraph
        nodes={[node("a", "frontend"), node("b", "checkout")]}
        edges={[edge("a", "b")]}
        selection={null}
        onSelect={onSelect}
        layoutNonce={0}
        fitNonce={0}
      />,
    );
    await waitFor(() => expect(screen.getByText("frontend")).toBeInTheDocument());
    expect(screen.getByText("checkout")).toBeInTheDocument();

    const card = screen.getByText("frontend");
    fireEvent.pointerDown(card, { clientX: 10, clientY: 10 });
    fireEvent.pointerUp(card, { clientX: 11, clientY: 10 });
    expect(onSelect).toHaveBeenLastCalledWith({ type: "node", id: "a" });

    const canvas = screen.getByTestId("service-graph");
    fireEvent.pointerDown(canvas, { clientX: 10, clientY: 10 });
    fireEvent.pointerUp(canvas, { clientX: 60, clientY: 10 });
    expect(onSelect).toHaveBeenCalledTimes(1);

    fireEvent.pointerDown(canvas, { clientX: 10, clientY: 10 });
    fireEvent.pointerUp(canvas, { clientX: 10, clientY: 10 });
    expect(onSelect).toHaveBeenLastCalledWith(null);

    const link = await waitFor(() => {
      const el = container.querySelector('[data-linkid="edge:a>b"] .sg-link-hit');
      expect(el).not.toBeNull();
      return el!;
    });
    fireEvent.pointerDown(link, { clientX: 5, clientY: 5 });
    fireEvent.pointerUp(link, { clientX: 5, clientY: 5 });
    expect(onSelect).toHaveBeenLastCalledWith({ type: "edge", id: "a>b" });
  });
});
