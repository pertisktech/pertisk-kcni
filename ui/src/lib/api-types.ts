// JSON contract served by pertisk-relay. Field names are snake_case on the wire.

export type IdentityKind = "pod" | "service" | "node" | "world" | "host" | "unknown";

export interface Identity {
  kind: IdentityKind;
  ip: string;
  namespace?: string;
  name?: string;
  workload?: string;
  workload_kind?: string;
  node?: string;
}

export type FlowKind = "new" | "close" | "drop";
export type FlowVerdict = "forwarded" | "translated" | "dropped" | "policy_denied";

export interface Flow {
  id: string;
  ts_ms: number;
  nodes: string[];
  kind: FlowKind;
  verdict: FlowVerdict;
  reason?: string;
  hook: string;
  family: 4 | 6;
  proto: string;
  src: string;
  sport: number;
  dst: string;
  dport: number;
  orig_src?: string;
  orig_sport?: number;
  orig_dst?: string;
  orig_dport?: number;
  tcp_flags?: string;
  reply_only: boolean;
  tx_packets: number;
  tx_bytes: number;
  rx_packets: number;
  rx_bytes: number;
  src_id: Identity;
  dst_id: Identity;
  service?: Identity;
  policies?: string[];
  request_id?: string;
}

export interface FlowsResponse {
  flows: Flow[];
  total: number;
  lost: number;
}

export type GraphNodeKind = "workload" | "service" | "node" | "world" | "host" | "unknown";
export type Health = "healthy" | "degraded" | "failing" | "idle";

export interface GraphNode {
  id: string;
  kind: GraphNodeKind;
  namespace?: string;
  name: string;
  label: string;
  workload_kind?: string;
  health: Health;
  flows_per_s: number;
  bytes_per_s: number;
  drops: number;
}

export type EdgeVerdict = "forwarded" | "mixed" | "denied";

export interface GraphEdge {
  id: string;
  source: string;
  target: string;
  flows: number;
  flows_per_s: number;
  bytes: number;
  bytes_per_s: number;
  packets: number;
  drops: number;
  policy_denies: number;
  rsts: number;
  drop_ratio: number;
  verdict: EdgeVerdict;
  protocols: string[];
  ports: number[];
}

export interface GraphResponse {
  nodes: GraphNode[];
  edges: GraphEdge[];
  window_s: number;
  generated_ms: number;
}

export interface AgentFlowStats {
  enabled: boolean;
  ring_len: number;
  ring_cap: number;
  events_total: number;
  rate_limited: number;
  lost: number;
  track_entries: number;
  track_capacity: number;
  edges: number;
}

export interface AgentNode {
  name: string;
  ip: string;
  available: boolean;
  ready: boolean;
  last_seen_ms: number;
  version?: string;
  kernel?: string;
  pod_cidr?: string;
  pod_cidr_v6?: string;
  endpoints: number;
  endpoint_capacity: number;
  ipam_allocated: number;
  ipam_free: number;
  peers: number;
  drops: Record<string, number>;
  flows: AgentFlowStats;
  error?: string;
}

export interface NodesResponse {
  nodes: AgentNode[];
}

export interface ServicePort {
  name?: string;
  port: number;
  target_port?: string;
  node_port?: number;
  protocol: string;
}

export interface ServiceBackend {
  ip: string;
  port?: number;
  pod?: string;
  node?: string;
  ready: boolean;
}

export interface ServiceInfo {
  namespace: string;
  name: string;
  type: string;
  cluster_ips: string[];
  external_ips: string[];
  lb_ips: string[];
  ports: ServicePort[];
  backends: ServiceBackend[];
  lease_holder?: string;
  pool?: string;
  selector?: Record<string, string>;
}

export interface ServicesResponse {
  services: ServiceInfo[];
}

export interface DropsResponse {
  by_reason: { reason: string; count: number }[];
  by_node: { node: string; count: number }[];
  by_policy: { policy: string; count: number }[];
  series: { ts_ms: number; drops: number; policy_denies: number }[];
  recent: Flow[];
}

export interface PolicyInfo {
  kind: string;
  namespace?: string;
  name: string;
  pod_selector: string;
  policy_types: string[];
  ingress_rules: number;
  egress_rules: number;
  selected_pods: number;
}

export interface PoliciesResponse {
  policies: PolicyInfo[];
}

export interface OverviewResponse {
  nodes_total: number;
  nodes_ready: number;
  agents_available: number;
  endpoints: number;
  ipam_allocated: number;
  ipam_free: number;
  peers: number;
  services: number;
  namespaces: string[];
  flows_per_s: number;
  drops_per_min: number;
  lost_events: number;
  series: { ts_ms: number; flows: number; drops: number; bytes: number }[];
  top_talkers: {
    source: string;
    target: string;
    source_id: string;
    target_id: string;
    bytes: number;
    flows: number;
  }[];
}

export type TrafficGroup = "namespace" | "workload";

export interface TrafficRow {
  key: string;
  namespace?: string;
  workload?: string;
  tx_bytes: number;
  rx_bytes: number;
  flows: number;
  drops: number;
  peers: number;
}

export interface TrafficResponse {
  rows: TrafficRow[];
  series: { ts_ms: number; bytes: number; flows: number }[];
}

export interface WorkloadPeer {
  peer: GraphNode;
  edge: GraphEdge;
}

export interface WorkloadResponse {
  workload: GraphNode;
  pods: { name: string; ip: string; node?: string; phase?: string }[];
  inbound: WorkloadPeer[];
  outbound: WorkloadPeer[];
}

export type AuthMode = "none" | "password";

export interface ClusterResponse {
  kcni_cluster?: unknown;
  relay_version: string;
  agent_versions: Record<string, number>;
  auth_mode: AuthMode;
}

/** A ConfigMap's `data`; `null` when it does not exist, `error` when unreadable. */
export interface ConfigMapResult {
  data?: Record<string, string> | null;
  error?: string;
}

export interface ConfigResponse {
  namespace: string;
  helm: ConfigMapResult;
  agent_config: ConfigMapResult;
}

export interface SessionResponse {
  auth_mode: AuthMode;
  authenticated: boolean;
  user?: string;
}

export interface LoginResponse {
  user: string;
}
