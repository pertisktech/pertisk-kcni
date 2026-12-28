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
  session = { auth_mode: "password", authenticated: false };
  fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url === "/api/v1/session") return json(session);
    if (url === "/api/v1/login") {
      const { username, password } = JSON.parse(String(init?.body)) as {
        username: string;
        password: string;
      };
      if (username !== "admin" || password !== "good-password") {
        return json({ error: "invalid username or password" }, 401);
      }
      session = { auth_mode: "password", authenticated: true, user: "admin" };
      return json({ user: session.user });
    }
    if (session.auth_mode === "password" && !session.authenticated) {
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

describe("Password sign-in", () => {
  it("redirects to /login and signs in with a username and password", async () => {
    const router = renderAt("/nodes");
    expect(await screen.findByLabelText("Username")).toBeInTheDocument();
    expect(router.state.location.pathname).toBe("/login");
    expect(screen.getByPlaceholderText("Password")).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText("Username"), { target: { value: "admin" } });
    fireEvent.change(screen.getByPlaceholderText("Password"), { target: { value: "bad" } });
    fireEvent.click(screen.getByRole("button", { name: /sign in/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent("invalid username or password");

    fireEvent.change(screen.getByPlaceholderText("Password"), {
      target: { value: "good-password" },
    });
    fireEvent.click(screen.getByRole("button", { name: /sign in/i }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/nodes"));
  });

  it("never shows the login form when auth is disabled", async () => {
    session = { auth_mode: "none", authenticated: false };
    const router = renderAt("/login");
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
  });
});
