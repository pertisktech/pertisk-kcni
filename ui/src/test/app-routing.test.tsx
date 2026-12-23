import { createRouter, rootRouteId } from "@tanstack/react-router";
import { describe, expect, it } from "vitest";

import { routeTree } from "@/routeTree.gen";

describe("App routing", () => {
  it.each([
    "/map",
    "/flows",
    "/traffic",
    "/services",
    "/drops",
    "/nodes",
    "/cluster",
    "/config",
    "/login",
  ])("matches the %s page", (path) => {
    const router = createRouter({ routeTree });
    expect(router.matchRoutes(path).at(-1)?.routeId).toBe(path);
  });

  it("matches the overview at /", () => {
    const router = createRouter({ routeTree });
    expect(router.matchRoutes("/").at(-1)?.routeId).not.toBe(rootRouteId);
  });

  it("matches workload detail pages", () => {
    const router = createRouter({ routeTree });
    const match = router.matchRoutes("/workloads/shop/frontend").at(-1);
    expect(match?.routeId).toBe("/workloads/$namespace/$name");
    expect(match?.params).toMatchObject({ namespace: "shop", name: "frontend" });
  });

  it.each(["/landing", "/billing", "/keys", "/signup"])("no longer serves %s", (path) => {
    const router = createRouter({ routeTree });
    expect(router.matchRoutes(path).at(-1)?.routeId).toBe(rootRouteId);
  });
});
