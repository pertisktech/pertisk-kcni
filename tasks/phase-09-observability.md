# Phase 9 — Observability and CLI

Operators can explain drops and inspect state without a debugger.

**Depends on:** Phase 6 (can overlap Phases 7–8)  
**Exit:** a failed ping is diagnosable from metrics, logs, and `pertiskctl`.

## Logging and health

- [x] Structured logs for ADD/DEL, map updates, attach failures, policy compile
- [x] Log level from ConfigMap
- [x] Liveness and readiness HTTP endpoints on the agent
- [x] Readiness fails if eBPF load or bpffs pin fails
- [x] Readiness succeeds while existing Pods still forward, even during a watch resync

## Metrics

- [x] Prometheus `/metrics`
- [x] Helm values `prometheus.enabled` and optional ServiceMonitor
- [x] Endpoint count, attach failures
- [x] Policy allow/deny counters
- [x] Drop counters by reason
- [x] Service backend count
- [x] Overlay peer count
- [x] IPAM allocated / free

## Flow and drop visibility

- [x] Ring buffer or perf event for drop samples (src, dst, proto, port, reason)
- [x] Rate-limit event export so a flood cannot stall the agent
- [x] `pertiskctl flows` or `pertiskctl drops` prints recent events

## CLI

- [x] `pertiskctl status` — agent, pin path, kernel, node CIDR
- [x] `pertiskctl endpoints` — Pod IP, ifindex, identity, container ID
- [x] `pertiskctl maps` — dump endpoints, services, policy
- [x] `pertiskctl policy` — compiled rules for a Pod
- [x] Talk to the agent over the Unix socket; do not require direct bpffs access for basic dumps
- [ ] After Phase 12, `pertiskctl` may read `KcniEndpoint` / `KcniNode` when the API is up, and still fall back to the local socket

## Docs

- [x] Troubleshooting page: node NotReady, Pod no IP, same-node fail, cross-node fail, ClusterIP fail, policy drop
- [x] Example Prometheus scrape config

## Exit checklist

- [x] Metrics scrape works from the lab cluster
- [x] CLI dumps match live map state
- [x] Troubleshooting doc covers the MVP failure modes
