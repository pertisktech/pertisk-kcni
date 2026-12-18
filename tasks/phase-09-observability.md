# Phase 9 — Observability and CLI

Operators can explain drops and inspect state without a debugger.

**Depends on:** Phase 6 (can overlap Phases 7–8)  
**Exit:** a failed ping is diagnosable from metrics, logs, and `pertiskctl`.

## Logging and health

- [ ] Structured logs for ADD/DEL, map updates, attach failures, policy compile
- [ ] Log level from ConfigMap
- [ ] Liveness and readiness HTTP endpoints on the agent
- [ ] Readiness fails if eBPF load or bpffs pin fails
- [ ] Readiness succeeds while existing Pods still forward, even during a watch resync

## Metrics

- [ ] Prometheus `/metrics`
- [ ] Helm values `prometheus.enabled` and optional ServiceMonitor
- [ ] Endpoint count, attach failures
- [ ] Policy allow/deny counters
- [ ] Drop counters by reason
- [ ] Service backend count
- [ ] Overlay peer count
- [ ] IPAM allocated / free

## Flow and drop visibility

- [ ] Ring buffer or perf event for drop samples (src, dst, proto, port, reason)
- [ ] Rate-limit event export so a flood cannot stall the agent
- [ ] `pertiskctl flows` or `pertiskctl drops` prints recent events

## CLI

- [ ] `pertiskctl status` — agent, pin path, kernel, node CIDR
- [ ] `pertiskctl endpoints` — Pod IP, ifindex, identity, container ID
- [ ] `pertiskctl maps` — dump endpoints, services, policy
- [ ] `pertiskctl policy` — compiled rules for a Pod
- [ ] Talk to the agent over the Unix socket; do not require direct bpffs access for basic dumps
- [ ] After Phase 12, `pertiskctl` may read `KcniEndpoint` / `KcniNode` when the API is up, and still fall back to the local socket

## Docs

- [ ] Troubleshooting page: node NotReady, Pod no IP, same-node fail, cross-node fail, ClusterIP fail, policy drop
- [ ] Example Prometheus scrape config

## Exit checklist

- [ ] Metrics scrape works from the lab cluster
- [ ] CLI dumps match live map state
- [ ] Troubleshooting doc covers the MVP failure modes
