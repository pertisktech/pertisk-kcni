#!/usr/bin/env bash
# Phase 2-4 kind lab: install the CNI, wait for Ready, ping/TCP, restart, DEL.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CLUSTER="${KIND_CLUSTER:-pertisk-kcni}"
NODE="${CLUSTER}-control-plane"
AGENT_BIN="${PERTISK_AGENT:-$ROOT/target/linux/release/pertisk-agent}"
CNI_BIN="${PERTISK_CNI:-$ROOT/target/linux/release/pertisk-cni}"
CTL_BIN="${PERTISKCTL:-$ROOT/target/linux/release/pertiskctl}"
EBPF_OBJ="${PERTISK_EBPF_OBJECT:-$ROOT/target/ebpf/bpfel-unknown-none/release/pertisk-ebpf}"
CONFLIST="$ROOT/deploy/cni/05-pertisk-kcni.conflist"

k() {
  docker exec -i "$NODE" kubectl --kubeconfig /etc/kubernetes/admin.conf "$@"
}

kx() {
  docker exec "$NODE" kubectl --kubeconfig /etc/kubernetes/admin.conf "$@"
}

if ! kind get clusters | grep -qx "$CLUSTER"; then
  kind create cluster --config "$ROOT/deploy/kind/kind-single.yaml"
fi

if [[ ! -x "$AGENT_BIN" || ! -x "$CNI_BIN" ]]; then
  echo "missing Linux binaries; build with CARGO_TARGET_DIR=target/linux" >&2
  exit 1
fi

docker cp "$AGENT_BIN" "$NODE:/usr/bin/pertisk-agent"
docker cp "$CNI_BIN" "$NODE:/opt/cni/bin/pertisk-cni"
if [[ -x "$CTL_BIN" ]]; then
  docker cp "$CTL_BIN" "$NODE:/usr/bin/pertiskctl"
  docker exec "$NODE" chmod +x /usr/bin/pertiskctl
fi
docker exec "$NODE" chmod +x /usr/bin/pertisk-agent /opt/cni/bin/pertisk-cni
docker exec "$NODE" mkdir -p /etc/cni/net.d /usr/lib/pertisk-kcni /var/lib/pertisk-kcni /run/pertisk-kcni /sys/fs/bpf
docker exec "$NODE" bash -lc 'mountpoint -q /sys/fs/bpf || mount -t bpf bpffs /sys/fs/bpf'
docker cp "$CONFLIST" "$NODE:/etc/cni/net.d/05-pertisk-kcni.conflist"
if [[ -f "$EBPF_OBJ" ]]; then
  docker cp "$EBPF_OBJ" "$NODE:/usr/lib/pertisk-kcni/pertisk-ebpf"
fi

docker exec "$NODE" bash -lc 'ls /opt/cni/bin'
docker exec "$NODE" bash -lc 'pkill -x pertisk-agent || true'
sleep 0.5
# ABI layout changed; drop stale pins before the new loader starts.
docker exec "$NODE" bash -lc 'rm -rf /sys/fs/bpf/pertisk'

CIDR="$(k get node "$NODE" -o jsonpath='{.spec.podCIDR}')"
if [[ -z "$CIDR" ]]; then
  CIDR="10.244.0.0/24"
fi

docker exec -d \
  -e PERTISK_POD_CIDR="$CIDR" \
  -e PERTISK_LOG=info \
  -e PERTISK_EBPF_OBJECT=/usr/lib/pertisk-kcni/pertisk-ebpf \
  "$NODE" /usr/bin/pertisk-agent serve

for _ in $(seq 1 50); do
  if docker exec "$NODE" test -S /run/pertisk-kcni/agent.sock; then
    break
  fi
  sleep 0.2
done
if ! docker exec "$NODE" test -S /run/pertisk-kcni/agent.sock; then
  echo "agent socket missing" >&2
  docker exec "$NODE" bash -lc 'ps aux | grep pertisk; ls -l /run/pertisk-kcni /sys/fs/bpf || true'
  exit 1
fi

echo "== wait for node Ready =="
k wait --for=condition=Ready "node/$NODE" --timeout=180s
k get nodes -o wide

echo "== test pods =="
k delete pod ping-a ping-b --ignore-not-found --wait=true
k apply -f - <<'EOF'
apiVersion: v1
kind: Pod
metadata:
  name: ping-a
spec:
  containers:
    - name: ping
      image: busybox:1.36
      command: ["sleep", "3600"]
---
apiVersion: v1
kind: Pod
metadata:
  name: ping-b
spec:
  containers:
    - name: ping
      image: busybox:1.36
      command: ["sleep", "3600"]
EOF

k wait --for=condition=Ready pod/ping-a --timeout=180s
k wait --for=condition=Ready pod/ping-b --timeout=180s

IP_A="$(k get pod ping-a -o jsonpath='{.status.podIP}')"
IP_B="$(k get pod ping-b -o jsonpath='{.status.podIP}')"
echo "ping-a $IP_A -> ping-b $IP_B"
kx exec ping-a -- ping -c 2 -W 2 "$IP_B"

echo "== TCP =="
docker exec -d "$NODE" kubectl --kubeconfig /etc/kubernetes/admin.conf exec ping-b -- \
  sh -c 'nc -l -p 18080 >/tmp/nc.out'
sleep 0.5
kx exec ping-a -- sh -c "echo pertisk-tcp | nc $IP_B 18080" &
TCP_PID=$!
sleep 2
kill "$TCP_PID" >/dev/null 2>&1 || true
wait "$TCP_PID" >/dev/null 2>&1 || true
kx exec ping-b -- grep -q pertisk-tcp /tmp/nc.out

echo "== eBPF pins and maps =="
docker exec "$NODE" bash -lc 'ls -l /sys/fs/bpf/pertisk /sys/fs/bpf/pertisk/progs /sys/fs/bpf/pertisk/links'
docker exec "$NODE" test -e /sys/fs/bpf/pertisk/ENDPOINTS
docker exec "$NODE" /usr/bin/pertiskctl status || true
docker exec "$NODE" /usr/bin/pertiskctl endpoints

echo "== restart agent; existing pods still ping =="
docker exec "$NODE" bash -lc 'pkill -x pertisk-agent || true'
sleep 0.5
docker exec -d \
  -e PERTISK_POD_CIDR="$CIDR" \
  -e PERTISK_LOG=info \
  -e PERTISK_EBPF_OBJECT=/usr/lib/pertisk-kcni/pertisk-ebpf \
  "$NODE" /usr/bin/pertisk-agent serve
for _ in $(seq 1 50); do
  if docker exec "$NODE" test -S /run/pertisk-kcni/agent.sock; then
    break
  fi
  sleep 0.2
done
kx exec ping-a -- ping -c 2 -W 2 "$IP_B"

echo "== delete ping-b; ping-a cannot reach old IP =="
k delete pod ping-b --wait=true
sleep 1
if kx exec ping-a -- ping -c 1 -W 1 "$IP_B"; then
  echo "deleted Pod IP is still reachable" >&2
  exit 1
fi

echo "== delete remaining pod and check leftovers =="
k delete pod ping-a --wait=true
sleep 2
IPAM="$(docker exec "$NODE" cat /var/lib/pertisk-kcni/ipam.json)"
echo "$IPAM"
if echo "$IPAM" | grep -q "$IP_A" || echo "$IPAM" | grep -q "$IP_B"; then
  echo "IPAM still holds deleted Pod addresses" >&2
  exit 1
fi

echo "lab-kind: ok"
