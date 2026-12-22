import type { Flow, Identity } from "@/lib/api-types";

export const podA: Identity = {
  kind: "pod",
  ip: "10.244.1.12",
  namespace: "shop",
  name: "frontend-7d9f-abcde",
  workload: "frontend",
  workload_kind: "Deployment",
  node: "node-a",
};

export const podB: Identity = {
  kind: "pod",
  ip: "10.244.2.7",
  namespace: "shop",
  name: "cart-5c4b-xyz12",
  workload: "cart",
  workload_kind: "Deployment",
  node: "node-b",
};

export const cartService: Identity = {
  kind: "service",
  ip: "10.96.0.40",
  namespace: "shop",
  name: "cart",
};

export function makeFlow(overrides: Partial<Flow> = {}): Flow {
  return {
    id: "f-1",
    ts_ms: Date.now() - 3000,
    nodes: ["node-a"],
    kind: "new",
    verdict: "translated",
    hook: "host_veth_ingress",
    family: 4,
    proto: "tcp",
    src: podA.ip,
    sport: 41234,
    dst: podB.ip,
    dport: 8080,
    orig_dst: cartService.ip,
    orig_dport: 80,
    tcp_flags: "SYN",
    reply_only: false,
    tx_packets: 3,
    tx_bytes: 1536,
    rx_packets: 2,
    rx_bytes: 512,
    src_id: podA,
    dst_id: podB,
    service: cartService,
    ...overrides,
  };
}

const { service: _service, orig_dst: _origDst, orig_dport: _origDport, ...plain } = makeFlow();

export const deniedFlow: Flow = {
  ...plain,
  id: "f-2",
  ts_ms: Date.now() - 10000,
  kind: "drop",
  verdict: "policy_denied",
  reason: "policy",
  dst: "203.0.113.9",
  dport: 443,
  dst_id: { kind: "world", ip: "203.0.113.9" },
  policies: ["shop/deny-egress"],
};
