import { afterEach, describe, expect, it, vi } from "vitest";
import {
  formatBytes,
  formatBytesRate,
  formatHostPort,
  formatNumber,
  formatPercent,
  formatRate,
  formatRelative,
} from "@/lib/format";
import { ApiError, NetworkError, buildQuery, request, safeNext } from "@/lib/api";

describe("format helpers", () => {
  it("formats bytes with binary units", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(1023)).toBe("1023 B");
    expect(formatBytes(1536)).toBe("1.5 KiB");
    expect(formatBytes(5 * 1024 * 1024)).toBe("5.0 MiB");
    expect(formatBytes(300 * 1024 * 1024)).toBe("300 MiB");
    expect(formatBytes(undefined)).toBe("—");
    expect(formatBytesRate(2048)).toBe("2.0 KiB/s");
  });

  it("formats rates with one decimal and counts with separators", () => {
    expect(formatRate(3.14159)).toBe("3.1");
    expect(formatRate(0)).toBe("0.0");
    expect(formatRate(0.0378)).toBe("0.038");
    expect(formatRate(12345.67)).toBe("12,345.7");
    expect(formatRate(Number.NaN)).toBe("—");
    expect(formatNumber(1234567)).toBe("1,234,567");
    expect(formatPercent(0.125)).toBe("12.5%");
  });

  it("formats relative times", () => {
    const now = 1_000_000_000;
    expect(formatRelative(now - 500, now)).toBe("just now");
    expect(formatRelative(now - 12_000, now)).toBe("12s ago");
    expect(formatRelative(now - 5 * 60_000, now)).toBe("5m ago");
    expect(formatRelative(now - 3 * 3_600_000, now)).toBe("3h ago");
    expect(formatRelative(now - 2 * 86_400_000, now)).toBe("2d ago");
  });

  it("brackets IPv6 host:port", () => {
    expect(formatHostPort("10.0.0.1", 80)).toBe("10.0.0.1:80");
    expect(formatHostPort("fd00::1", 443)).toBe("[fd00::1]:443");
    expect(formatHostPort("10.0.0.1")).toBe("10.0.0.1");
  });
});

describe("api client", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("builds query strings without empty values", () => {
    expect(buildQuery({ namespace: "", window_s: 900, q: "a b", x: undefined })).toBe(
      "?window_s=900&q=a+b",
    );
    expect(buildQuery({})).toBe("");
  });

  it("sends same-origin credentials and parses JSON", async () => {
    const fetchMock = vi.fn(async () => new Response(JSON.stringify({ ok: 1 }), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    await expect(request("/api/v1/x")).resolves.toEqual({ ok: 1 });
    const init = (fetchMock.mock.calls[0] as unknown as [string, RequestInit])[1];
    expect(init.credentials).toBe("same-origin");
  });

  it("throws ApiError with the relay error message", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify({ error: "boom" }), { status: 500 })),
    );
    const err = await request("/api/v1/x").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect((err as ApiError).status).toBe(500);
    expect((err as ApiError).message).toBe("boom");
  });

  it("does not redirect on 401 when disabled and wraps network failures", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify({ error: "no" }), { status: 401 })),
    );
    const err = await request("/api/v1/session", { redirectOn401: false }).catch((e: unknown) => e);
    expect((err as ApiError).unauthorized).toBe(true);

    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new TypeError("offline");
      }),
    );
    await expect(request("/api/v1/x")).rejects.toBeInstanceOf(NetworkError);
  });

  it("only accepts relative post-login targets", () => {
    expect(safeNext("/flows?verdict=dropped")).toBe("/flows?verdict=dropped");
    expect(safeNext(undefined)).toBe("/");
    expect(safeNext("https://evil.example")).toBe("/");
    expect(safeNext("//evil.example")).toBe("/");
    expect(safeNext("/\\evil.example")).toBe("/");
    expect(safeNext("/login")).toBe("/");
  });
});
