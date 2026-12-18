# Performance baseline

Numbers below are from the two-node kind lab on this machine, recorded on 2026-12-18 by `scripts/lab-kind-hardening.sh` with image `pertisk-kcni:dev` and kernel 7.0.14-linuxkit. They are a lab baseline only, not a production SLA. Overlay, Docker Desktop networking, and kind node images dominate the result.

| Measurement | Result |
| --- | --- |
| Same-node ping (10 packets) | min/avg/max 0.028/0.064/0.142 ms |
| Cross-node ping (10 packets) | min/avg/max 0.108/0.170/0.298 ms |
| Cross-node TCP (8 MiB wget) | 176.4 ms (~45.4 MiB/s) |
| Agent RSS idle (after CoreDNS Ready) | control-plane 19320 kB; worker 20292 kB |
| Agent RSS with one ping Pod per node | control-plane 20128 kB; worker 20720 kB |

Helm requests stay at 50m CPU / 64Mi memory. Limits are 500m CPU / 128Mi memory, above the measured ~20 MiB RSS on this lab with a handful of endpoints.

Re-run:

```bash
SKIP_BUILD=1 ./scripts/lab-kind-hardening.sh
```
