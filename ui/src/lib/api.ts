import type {
  ClusterResponse,
  ConfigResponse,
  DropsResponse,
  FlowsResponse,
  GraphResponse,
  LoginResponse,
  NodesResponse,
  OverviewResponse,
  PoliciesResponse,
  ServicesResponse,
  SessionResponse,
  TrafficGroup,
  TrafficResponse,
  WorkloadResponse,
} from "./api-types";

export type QueryValue = string | number | boolean | null | undefined;
export type Query = Record<string, QueryValue>;

/** Non-2xx response from the relay; `message` carries the relay's `{ error }` text. */
export class ApiError extends Error {
  readonly status: number;
  readonly path: string;
  constructor(status: number, message: string, path: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.path = path;
  }
  get unauthorized() {
    return this.status === 401;
  }
}

/** Network failure or a response that is not valid JSON. */
export class NetworkError extends Error {
  constructor(message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = "NetworkError";
  }
}

export const LOGIN_PATH = "/login";

/** Only same-origin relative paths are accepted as a post-login target. */
export function safeNext(next: string | undefined): string {
  if (!next || !next.startsWith("/") || /^\/[/\\]/.test(next) || next.startsWith(LOGIN_PATH)) {
    return "/";
  }
  return next;
}

/** Serializes a query object, skipping empty values. */
export function buildQuery(query: Query = {}): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) {
    if (value === undefined || value === null || value === "" || value === false) continue;
    params.set(key, String(value));
  }
  const text = params.toString();
  return text ? `?${text}` : "";
}

function redirectToLogin() {
  if (typeof window === "undefined") return;
  const { pathname, search } = window.location;
  if (pathname === LOGIN_PATH) return;
  const next = encodeURIComponent(pathname + search);
  window.location.assign(`${LOGIN_PATH}?next=${next}`);
}

interface RequestOptions {
  method?: "GET" | "POST";
  body?: unknown;
  signal?: AbortSignal;
  /** Redirect to the login page on 401. Disabled for session/login calls. */
  redirectOn401?: boolean;
}

export async function request<T>(path: string, options: RequestOptions = {}): Promise<T> {
  const { method = "GET", body, signal, redirectOn401 = true } = options;
  const init: RequestInit = {
    method,
    credentials: "same-origin",
    headers: {
      Accept: "application/json",
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    },
  };
  if (body !== undefined) init.body = JSON.stringify(body);
  if (signal) init.signal = signal;

  let response: Response;
  try {
    response = await fetch(path, init);
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    throw new NetworkError("Could not reach the relay", { cause: error });
  }

  if (!response.ok) {
    let message = `${response.status} ${response.statusText || "request failed"}`.trim();
    try {
      const data = (await response.json()) as { error?: unknown };
      if (typeof data.error === "string" && data.error) message = data.error;
    } catch {
      /* body was not JSON */
    }
    if (response.status === 401 && redirectOn401 && !signal?.aborted) redirectToLogin();
    throw new ApiError(response.status, message, path);
  }

  if (response.status === 204) return undefined as T;
  const text = await response.text();
  if (!text) return undefined as T;
  try {
    return JSON.parse(text) as T;
  } catch (error) {
    throw new NetworkError(`Invalid JSON from ${path}`, { cause: error });
  }
}

export interface FlowQuery {
  namespace?: string;
  workload?: string;
  pod?: string;
  verdict?: string;
  kind?: string;
  proto?: string;
  port?: string | number;
  ip?: string;
  q?: string;
  src?: string;
  dst?: string;
  limit?: number;
  since_ms?: number;
}

const enc = encodeURIComponent;

export const api = {
  overview: (windowS: number, signal?: AbortSignal) =>
    request<OverviewResponse>(`/api/v1/overview${buildQuery({ window_s: windowS })}`, {
      ...(signal && { signal }),
    }),
  flows: (query: FlowQuery, signal?: AbortSignal) =>
    request<FlowsResponse>(`/api/v1/flows${buildQuery({ ...query })}`, {
      ...(signal && { signal }),
    }),
  flowStreamUrl: (query: FlowQuery) => `/api/v1/flows/stream${buildQuery({ ...query })}`,
  graph: (namespace: string, windowS: number, signal?: AbortSignal) =>
    request<GraphResponse>(`/api/v1/graph${buildQuery({ namespace, window_s: windowS })}`, {
      ...(signal && { signal }),
    }),
  nodes: (signal?: AbortSignal) =>
    request<NodesResponse>("/api/v1/nodes", { ...(signal && { signal }) }),
  services: (namespace: string, signal?: AbortSignal) =>
    request<ServicesResponse>(`/api/v1/services${buildQuery({ namespace })}`, {
      ...(signal && { signal }),
    }),
  drops: (namespace: string, windowS: number, signal?: AbortSignal) =>
    request<DropsResponse>(`/api/v1/drops${buildQuery({ namespace, window_s: windowS })}`, {
      ...(signal && { signal }),
    }),
  policies: (namespace: string, signal?: AbortSignal) =>
    request<PoliciesResponse>(`/api/v1/policies${buildQuery({ namespace })}`, {
      ...(signal && { signal }),
    }),
  traffic: (group: TrafficGroup, namespace: string, windowS: number, signal?: AbortSignal) =>
    request<TrafficResponse>(
      `/api/v1/traffic${buildQuery({ window_s: windowS, group, namespace })}`,
      { ...(signal && { signal }) },
    ),
  workload: (namespace: string, name: string, windowS: number, signal?: AbortSignal) =>
    request<WorkloadResponse>(
      `/api/v1/workloads/${enc(namespace)}/${enc(name)}${buildQuery({ window_s: windowS })}`,
      { ...(signal && { signal }) },
    ),
  cluster: (signal?: AbortSignal) =>
    request<ClusterResponse>("/api/v1/cluster", { ...(signal && { signal }) }),
  config: (signal?: AbortSignal) =>
    request<ConfigResponse>("/api/v1/config", { ...(signal && { signal }) }),
  session: () => request<SessionResponse>("/api/v1/session", { redirectOn401: false }),
  login: (username: string, password: string) =>
    request<LoginResponse>("/api/v1/login", {
      method: "POST",
      body: { username, password },
      redirectOn401: false,
    }),
  logout: () => request<void>("/api/v1/logout", { method: "POST", redirectOn401: false }),
};

export function errorMessage(error: unknown): string {
  if (error instanceof ApiError || error instanceof NetworkError) return error.message;
  if (error instanceof Error) return error.message;
  return String(error);
}
