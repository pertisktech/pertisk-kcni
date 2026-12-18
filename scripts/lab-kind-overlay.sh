#!/usr/bin/env bash
# Phase 5 lab: two-node kind, Geneve overlay, cross-node ping/TCP/MTU.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CLUSTER="${KIND_CLUSTER:-pertisk-kcni}"
AGENT_BIN="${PERTISK_AGENT:-$ROOT/target/linux/release/pertisk-agent}"
CNI_BIN="${PERTISK_CNI:-$ROOT/target/linux/release/pertisk-cni}"
CTL_BIN="${PERTISKCTL:-$ROOT/target/linux/release/pertiskctl}"
EBPF_OBJ="${PERTISK_EBPF_OBJECT:-$ROOT/target/ebpf/bpfel-unknown-none/release/pertisk-ebpf}"
CONFLIST="$ROOT/deploy/cni/05-pertisk-kcni.conflist"

node_count() {
  kind get nodes --name "$CLUSTER" 2>/dev/null | wc -l | tr -d ' '
}

if kind get clusters | grep -qx "$CLUSTER"; then
  if [[ "$(node_count)" != "2" ]]; then
    kind delete cluster --name "$CLUSTER"
  fi
fi
if ! kind get clusters | grep -qx "$CLUSTER"; then
  kind create cluster --config "$ROOT/deploy/kind/kind.yaml"
fi

CP="${CLUSTER}-control-plane"
WORKER="${CLUSTER}-worker"

k() {
  docker exec -i "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf "$@"
}
kx() {
  docker exec "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf "$@"
}

install_node() {
  local node="$1"
  docker exec "$node" mkdir -p /opt/cni/bin /etc/cni/net.d /usr/lib/pertisk-kcni /var/lib/pertisk-kcni /run/pertisk-kcni /sys/fs/bpf
  docker cp "$AGENT_BIN" "$node:/usr/bin/pertisk-agent"
  docker cp "$CNI_BIN" "$node:/opt/cni/bin/pertisk-cni"
  docker cp "$CTL_BIN" "$node:/usr/bin/pertiskctl"
  docker cp "$CONFLIST" "$node:/etc/cni/net.d/05-pertisk-kcni.conflist"
  docker cp "$EBPF_OBJ" "$node:/usr/lib/pertisk-kcni/pertisk-ebpf"
  docker exec "$node" chmod +x /usr/bin/pertisk-agent /usr/bin/pertiskctl /opt/cni/bin/pertisk-cni
  docker exec "$node" bash -lc 'mountpoint -q /sys/fs/bpf || mount -t bpf bpffs /sys/fs/bpf'
  docker exec "$node" bash -lc 'pkill -x pertisk-agent || true'
  docker exec "$node" bash -lc 'rm -rf /sys/fs/bpf/pertisk'
  docker exec "$node" ip link set eth0 mtu 1500
}

start_agent() {
  local node="$1"
  local cidr
  cidr="$(kx get node "$node" -o jsonpath='{.spec.podCIDR}')"
  docker exec -d \
    -e PERTISK_POD_CIDR="$cidr" \
    -e PERTISK_LOG=info \
    -e PERTISK_EBPF_OBJECT=/usr/lib/pertisk-kcni/pertisk-ebpf \
    "$node" /usr/bin/pertisk-agent serve
  for _ in $(seq 1 50); do
    if docker exec "$node" test -S /run/pertisk-kcni/agent.sock; then
      return 0
    fi
    sleep 0.2
  done
  echo "agent socket missing on $node" >&2
  docker exec "$node" bash -lc 'ls -l /run/pertisk-kcni /sys/fs/bpf /var/lib/pertisk-kcni || true'
  exit 1
}

if [[ ! -x "$AGENT_BIN" || ! -x "$CNI_BIN" || ! -x "$CTL_BIN" || ! -f "$EBPF_OBJ" ]]; then
  echo "missing Linux binaries or eBPF object" >&2
  exit 1
fi

install_node "$CP"
install_node "$WORKER"
start_agent "$CP"
start_agent "$WORKER"

CP_CIDR="$(kx get node "$CP" -o jsonpath='{.spec.podCIDR}')"
WORKER_CIDR="$(kx get node "$WORKER" -o jsonpath='{.spec.podCIDR}')"
CP_IP="$(kx get node "$CP" -o jsonpath='{.status.addresses[?(@.type=="InternalIP")].address}')"
WORKER_IP="$(kx get node "$WORKER" -o jsonpath='{.status.addresses[?(@.type=="InternalIP")].address}')"
echo "control-plane $CP_CIDR $CP_IP  worker $WORKER_CIDR $WORKER_IP"

docker exec "$CP" /usr/bin/pertiskctl peer add "$WORKER_CIDR" "$WORKER_IP"
docker exec "$WORKER" /usr/bin/pertiskctl peer add "$CP_CIDR" "$CP_IP"

echo "== overlay devices =="
docker exec "$CP" bash -lc 'ip -d link show pertisk0; cat /sys/class/net/pertisk0/mtu /sys/class/net/eth0/mtu'
docker exec "$WORKER" bash -lc 'ip -d link show pertisk0; cat /sys/class/net/pertisk0/mtu'

echo "== wait for nodes Ready =="
kx wait --for=condition=Ready "node/$CP" --timeout=180s
kx wait --for=condition=Ready "node/$WORKER" --timeout=180s

k delete pod ping-a ping-b --ignore-not-found --wait=true
k apply -f - <<EOF
apiVersion: v1
kind: Pod
metadata:
  name: ping-a
spec:
  nodeName: $CP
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
  nodeName: $WORKER
  containers:
    - name: ping
      image: busybox:1.36
      command: ["sleep", "3600"]
EOF

kx wait --for=condition=Ready pod/ping-a --timeout=180s
kx wait --for=condition=Ready pod/ping-b --timeout=180s

IP_A="$(kx get pod ping-a -o jsonpath='{.status.podIP}')"
IP_B="$(kx get pod ping-b -o jsonpath='{.status.podIP}')"
echo "ping-a $IP_A -> ping-b $IP_B"
kx exec ping-a -- ping -c 2 -W 2 "$IP_B"
kx exec ping-b -- ping -c 2 -W 2 "$IP_A"

echo "== TCP =="
docker exec -d "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf exec ping-b -- \
  sh -c 'nc -l -p 18080 >/tmp/nc.out'
sleep 0.5
kx exec ping-a -- sh -c "echo pertisk-tcp | nc $IP_B 18080" &
TCP_PID=$!
sleep 2
kill "$TCP_PID" >/dev/null 2>&1 || true
wait "$TCP_PID" >/dev/null 2>&1 || true
kx exec ping-b -- grep -q pertisk-tcp /tmp/nc.out

echo "== MTU =="
OVERLAY_MTU="$(docker exec "$CP" cat /sys/class/net/pertisk0/mtu)"
UNDERLAY_MTU="$(docker exec "$CP" cat /sys/class/net/eth0/mtu)"
if [[ "$OVERLAY_MTU" -ne $((UNDERLAY_MTU - 50)) ]]; then
  echo "overlay MTU $OVERLAY_MTU is not underlay $UNDERLAY_MTU minus 50" >&2
  exit 1
fi
POD_MTU="$(kx exec ping-a -- cat /sys/class/net/eth0/mtu)"
if [[ "$POD_MTU" -ne "$OVERLAY_MTU" ]]; then
  echo "pod MTU $POD_MTU does not match overlay MTU $OVERLAY_MTU" >&2
  exit 1
fi
PAYLOAD=$((OVERLAY_MTU - 28))
kx exec ping-a -- ping -c 1 -W 2 -s "$PAYLOAD" "$IP_B"

echo "== restart local agent; cross-node ping recovers =="
docker exec "$CP" bash -lc 'pkill -x pertisk-agent || true'
sleep 0.5
start_agent "$CP"
docker exec "$CP" /usr/bin/pertiskctl peer add "$WORKER_CIDR" "$WORKER_IP"
kx exec ping-a -- ping -c 2 -W 2 "$IP_B"

echo "== remove peer; cross-node ping fails closed =="
docker exec "$CP" /usr/bin/pertiskctl peer del "$WORKER_CIDR"
if kx exec ping-a -- ping -c 1 -W 1 "$IP_B"; then
  echo "cross-node ping succeeded after peer removal" >&2
  exit 1
fi
docker exec "$CP" /usr/bin/pertiskctl peer add "$WORKER_CIDR" "$WORKER_IP"
kx exec ping-a -- ping -c 2 -W 2 "$IP_B"

echo "== stop remote agent; pinned datapath still forwards =="
docker exec "$WORKER" bash -lc 'pkill -x pertisk-agent || true'
sleep 0.5
kx exec ping-a -- ping -c 2 -W 2 "$IP_B"
start_agent "$WORKER"
docker exec "$WORKER" /usr/bin/pertiskctl peer add "$CP_CIDR" "$CP_IP"

echo "lab-kind-overlay: ok"
