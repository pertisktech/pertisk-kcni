import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createAppRouter } from "@/router";
import type { FlowsResponse, OverviewResponse, SessionResponse } from "@/lib/api-types";
import { deniedFlow, makeFlow } from "./fixtures";

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  static readonly CLOSED = 2;
  readonly url: string;
  readyState = 0;
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  private listeners = new Map<string, ((e: MessageEvent<string>) => void)[]>();
  constructor(url: string) {
    this.url = url;
    FakeEventSource.instances.push(this);
  }
  addEventListener(type: string, fn: (e: MessageEvent<string>) => void) {
    this.listeners.set(type, [...(this.listeners.get(type) ?? []), fn]);
  }
  emit(type: string, data: unknown) {
    const event = new MessageEvent(type, { data: JSON.stringify(data) });
    for (const fn of this.listeners.get(type) ?? []) fn(event);
  }
  close() {
    this.readyState = FakeEventSource.CLOSED;
  }
}

const session: SessionResponse = { auth_mode: "none", authenticated: true };
const overview: OverviewResponse = {
  nodes_total: 2,
  nodes_ready: 2,
  agents_available: 2,
  endpoints: 10,
  ipam_allocated: 10,
  ipam_free: 500,
  peers: 1,
  services: 3,
  namespaces: ["shop", "kube-system"],
  flows_per_s: 1.5,
  drops_per_min: 0,
  lost_events: 0,
  series: [],
  top_talkers: [],
};
const flows: FlowsResponse = { flows: [makeFlow(), deniedFlow], total: 2, lost: 0 };

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

let fetchMock: ReturnType<typeof vi.fn>;

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.startsWith("/api/v1/session")) return json(session);
    if (url.startsWith("/api/v1/overview")) return json(overview);
    if (url.startsWith("/api/v1/flows")) return json(flows);
    return json({ error: "not found" }, 404);
  });
  vi.stubGlobal("fetch", fetchMock);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
});

function renderAt(path: string) {
  const router = createAppRouter(createMemoryHistory({ initialEntries: [path] }));
  render(<RouterProvider router={router} />);
  return router;
}

describe("Flows page", () => {
  it("renders flows from the relay with identities and verdicts", async () => {
    renderAt("/flows");
    expect(await screen.findByRole("heading", { name: "Flows", level: 1 })).toBeInTheDocument();
    const table = await screen.findByRole("table");
    await within(table).findAllByText("shop/frontend");
    expect(within(table).getByText("shop/cart")).toBeInTheDocument();
    expect(within(table).getByText("svc shop/cart")).toBeInTheDocument();
    expect(within(table).getByText("world 203.0.113.9")).toBeInTheDocument();
    expect(within(table).getByText("Translated")).toBeInTheDocument();
    expect(within(table).getByText("Policy denied")).toBeInTheDocument();
    expect(within(table).getAllByText("2.0 KiB")).toHaveLength(2);

    const flowCall = fetchMock.mock.calls.find(([u]) => String(u).startsWith("/api/v1/flows?"));
    expect(String(flowCall?.[0])).toContain("limit=500");
    const init = (flowCall as unknown as [string, RequestInit])[1];
    expect(init.credentials).toBe("same-origin");
  });

  it("opens the flow drawer with translation and policy details", async () => {
    renderAt("/flows");
    const table = await screen.findByRole("table");
    const cell = await within(table).findByText("Translated");
    fireEvent.click(cell.closest("tr")!);
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("10.96.0.40:80 → 10.244.2.7:8080")).toBeInTheDocument();
    expect(within(dialog).getByText("Source identity")).toBeInTheDocument();
    expect(within(dialog).getByText("SYN")).toBeInTheDocument();
  });

  it("passes URL filters to the relay and appends streamed flows", async () => {
    renderAt("/flows?verdict=translated");
    const table = await screen.findByRole("table");
    await within(table).findByText("Translated");
    await waitFor(() => expect(FakeEventSource.instances.length).toBeGreaterThan(0));
    const stream = FakeEventSource.instances.at(-1)!;
    expect(stream.url).toContain("/api/v1/flows/stream?");
    expect(stream.url).toContain("verdict=translated");

    act(() => {
      stream.emit(
        "flow",
        makeFlow({ id: "live-1", dport: 9999, src_id: { kind: "world", ip: "198.51.100.1" } }),
      );
      stream.emit("flow", makeFlow({ id: "live-2", verdict: "dropped" }));
    });
    expect(
      await within(table).findByText("world 198.51.100.1", {}, { timeout: 2000 }),
    ).toBeInTheDocument();
    expect(within(table).queryByText("Dropped")).not.toBeInTheDocument();
  });

  it("pauses and resumes the live stream", async () => {
    renderAt("/flows");
    await screen.findByRole("table");
    await waitFor(() => expect(FakeEventSource.instances.length).toBeGreaterThan(0));
    const first = FakeEventSource.instances.at(-1)!;
    fireEvent.click(screen.getByRole("button", { name: /pause/i }));
    expect(first.readyState).toBe(FakeEventSource.CLOSED);
    expect(screen.getByRole("button", { name: /resume/i })).toBeInTheDocument();
  });
});
