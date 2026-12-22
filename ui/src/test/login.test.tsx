import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createAppRouter } from "@/router";
import type { SessionResponse } from "@/lib/api-types";

let session: SessionResponse;
let fetchMock: ReturnType<typeof vi.fn>;

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status });
}

beforeEach(() => {
  session = { auth_mode: "token", authenticated: false };
  fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url === "/api/v1/session") return json(session);
    if (url === "/api/v1/login") {
      const { token } = JSON.parse(String(init?.body)) as { token: string };
      if (token !== "good-token") return json({ error: "token rejected" }, 401);
      session = {
        auth_mode: "token",
        authenticated: true,
        user: "system:serviceaccount:ops:viewer",
      };
      return json({ user: session.user });
    }
    if (session.auth_mode === "token" && !session.authenticated) {
      return json({ error: "unauthorized" }, 401);
    }
    if (url.startsWith("/api/v1/overview")) {
      return json({
        namespaces: [],
        agents_available: 0,
        nodes_total: 0,
        series: [],
        top_talkers: [],
      });
    }
    if (url.startsWith("/api/v1/nodes")) return json({ nodes: [] });
    return json({ error: "not found" }, 404);
  });
  vi.stubGlobal("fetch", fetchMock);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function renderAt(path: string) {
  const router = createAppRouter(createMemoryHistory({ initialEntries: [path] }));
  render(<RouterProvider router={router} />);
  return router;
}

describe("Token sign-in", () => {
  it("redirects to /login and signs in with a bearer token", async () => {
    const router = renderAt("/nodes");
    expect(await screen.findByLabelText("Bearer token", { exact: false })).toBeInTheDocument();
    expect(router.state.location.pathname).toBe("/login");
    expect(screen.getByText(/kubectl create token/)).toBeInTheDocument();

    fireEvent.change(screen.getByPlaceholderText(/eyJ/), { target: { value: "bad" } });
    fireEvent.click(screen.getByRole("button", { name: /sign in/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent("token rejected");

    fireEvent.change(screen.getByPlaceholderText(/eyJ/), { target: { value: "good-token" } });
    fireEvent.click(screen.getByRole("button", { name: /sign in/i }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/nodes"));
  });

  it("never shows the login form when auth is disabled", async () => {
    session = { auth_mode: "none", authenticated: false };
    const router = renderAt("/login");
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
  });
});
