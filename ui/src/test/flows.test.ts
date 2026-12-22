import { describe, expect, it } from "vitest";
import {
  emptyFlowFilters,
  flowFiltersToQuery,
  flowTranslation,
  flowsToCsv,
  matchesFlowFilters,
  mergeFlows,
  parseFlowSearch,
} from "@/lib/flows";
import { deniedFlow, makeFlow } from "./fixtures";

describe("flow filters", () => {
  const flow = makeFlow();

  it("matches namespace, verdict, kind, proto, port and text", () => {
    expect(matchesFlowFilters(flow, emptyFlowFilters)).toBe(true);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, namespace: "shop" })).toBe(true);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, namespace: "kube-system" })).toBe(false);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, verdict: "translated" })).toBe(true);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, verdict: "dropped" })).toBe(false);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, kind: "drop" })).toBe(false);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, proto: "TCP" })).toBe(true);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, port: "8080" })).toBe(true);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, port: "80" })).toBe(true);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, port: "53" })).toBe(false);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, q: "svc shop/cart" })).toBe(true);
    expect(matchesFlowFilters(deniedFlow, { ...emptyFlowFilters, q: "deny-egress" })).toBe(true);
    expect(matchesFlowFilters(flow, { ...emptyFlowFilters, q: "nothing-like-this" })).toBe(false);
  });

  it("builds relay queries from filters", () => {
    expect(
      flowFiltersToQuery(
        { ...emptyFlowFilters, namespace: "shop", verdict: "dropped", port: " 443 ", q: "" },
        { src: "wl:shop/frontend" },
      ),
    ).toEqual({ src: "wl:shop/frontend", namespace: "shop", verdict: "dropped", port: "443" });
  });

  it("parses URL search params", () => {
    expect(parseFlowSearch({ verdict: "dropped", port: 443, junk: "x", q: "" })).toEqual({
      verdict: "dropped",
      port: "443",
    });
  });

  it("merges newest first, dedupes by id and caps the list", () => {
    const old = [makeFlow({ id: "a", ts_ms: 100 }), makeFlow({ id: "b", ts_ms: 50 })];
    const merged = mergeFlows(old, [
      makeFlow({ id: "c", ts_ms: 200 }),
      makeFlow({ id: "a", ts_ms: 100 }),
      makeFlow({ id: "d", ts_ms: 300 }),
    ]);
    expect(merged.map((f) => f.id)).toEqual(["d", "c", "a", "b"]);
    expect(mergeFlows(old, [makeFlow({ id: "z", ts_ms: 999 })], 2).map((f) => f.id)).toEqual([
      "z",
      "a",
    ]);
  });

  it("describes service translation", () => {
    expect(flowTranslation(makeFlow())).toBe("10.96.0.40:80 → 10.244.2.7:8080");
    expect(flowTranslation(deniedFlow)).toBeNull();
  });
});

describe("flow CSV export", () => {
  it("writes a header and escapes cells", () => {
    const csv = flowsToCsv([makeFlow({ reason: 'has "quotes", commas' }), deniedFlow]);
    const lines = csv.trim().split("\n");
    expect(lines).toHaveLength(3);
    expect(lines[0]).toMatch(/^time,id,kind,verdict,reason,source,/);
    expect(lines[1]).toContain('"has ""quotes"", commas"');
    expect(lines[1]).toContain("shop/frontend");
    expect(lines[1]).toContain("svc shop/cart");
    expect(lines[2]).toContain("world 203.0.113.9");
    expect(lines[2]).toContain("shop/deny-egress");
  });
});
