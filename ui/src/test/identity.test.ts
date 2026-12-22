import { describe, expect, it } from "vitest";
import {
  identityLabel,
  identityNodeId,
  identityWorkload,
  parseWorkloadNodeId,
} from "@/lib/identity";
import { cartService, podA } from "./fixtures";

describe("identity labels", () => {
  it("labels each identity kind per the relay contract", () => {
    expect(identityLabel(podA)).toBe("shop/frontend");
    expect(identityLabel({ kind: "pod", ip: "10.0.0.5", namespace: "a", name: "solo" })).toBe(
      "a/solo",
    );
    expect(identityLabel(cartService)).toBe("svc shop/cart");
    expect(identityLabel({ kind: "node", ip: "192.168.1.2", name: "node-a" })).toBe("node node-a");
    expect(identityLabel({ kind: "world", ip: "1.1.1.1" })).toBe("world 1.1.1.1");
    expect(identityLabel({ kind: "host", ip: "192.168.1.2" })).toBe("host 192.168.1.2");
    expect(identityLabel({ kind: "unknown", ip: "10.9.9.9" })).toBe("10.9.9.9");
    expect(identityLabel(undefined)).toBe("unknown");
  });

  it("maps identities to workload routes and graph node ids", () => {
    expect(identityWorkload(podA)).toEqual({ namespace: "shop", name: "frontend" });
    expect(identityWorkload(cartService)).toBeNull();
    expect(identityNodeId(podA)).toBe("wl:shop/frontend");
    expect(identityNodeId(cartService)).toBe("svc:shop/cart");
    expect(identityNodeId({ kind: "world", ip: "8.8.8.8" })).toBe("world");
    expect(parseWorkloadNodeId("wl:shop/frontend")).toEqual({
      namespace: "shop",
      name: "frontend",
    });
    expect(parseWorkloadNodeId("svc:shop/cart")).toBeNull();
    expect(parseWorkloadNodeId("wl:broken")).toBeNull();
  });
});
