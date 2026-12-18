#!/usr/bin/env bash
# Phase 10 lab: leak/soak, restart without node flap, resource and performance baseline.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CLUSTER="${KIND_CLUSTER:-pertisk-kcni}"
IMAGE="${PERTISK_IMAGE:-pertisk-kcni:dev}"
SKIP_BUILD="${SKIP_BUILD:-0}"
SOAK_ITERS="${SOAK_ITERS:-12}"

CP="${CLUSTER}-control-plane"
WORKER="${CLUSTER}-worker"

k() {
  docker exec -i "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf "$@"
}
kx() {
  docker exec "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf "$@"
}

leftover_veths() {
  local node="$1"
  docker exec "$node" bash -lc "ip -o link show | awk -F': ' '{print \$2}' | grep -c '^ptk' || true"
}

if [[ "$SKIP_BUILD" != "1" ]]; then
  docker build -f "$ROOT/docker/Dockerfile" -t "$IMAGE" "$ROOT"
fi

kind delete cluster --name "$CLUSTER" >/dev/null 2>&1 || true
kind create cluster --config "$ROOT/deploy/kind/kind.yaml"
kind load docker-image "$IMAGE" --name "$CLUSTER"

KUBECONFIG_FILE="$(mktemp)"
trap 'rm -f "$KUBECONFIG_FILE"' EXIT
kind get kubeconfig --name "$CLUSTER" > "$KUBECONFIG_FILE"
CP_IP="$(docker exec "$CP" hostname -I | awk '{print $1}')"
KUBECONFIG="$KUBECONFIG_FILE" helm upgrade --install pertisk-kcni "$ROOT/deploy/helm/pertisk-kcni" \
  --namespace kube-system \
  --values "$ROOT/deploy/helm/pertisk-kcni/values.kind.yaml" \
  --set image.repository="${IMAGE%:*}" \
  --set image.tag="${IMAGE##*:}" \
  --set image.pullPolicy=Never \
  --set k8sServiceHost="$CP_IP" \
  --set k8sServicePort=6443 \
  --set prometheus.enabled=true \
  --wait --timeout 3m

kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
kx wait --for=condition=Ready "node/$CP" --timeout=180s
kx wait --for=condition=Ready "node/$WORKER" --timeout=180s
kx -n kube-system wait --for=condition=Ready pod -l k8s-app=kube-dns --timeout=180s

record_rss() {
  local label="$1"
  local node pid rss
  for node in "$CP" "$WORKER"; do
    pid="$(docker exec "$node" pidof pertisk-agent | awk '{print $1}')"
    rss="$(docker exec "$node" awk '/VmRSS/ {print $2}' "/proc/${pid}/status")"
    echo "$label $node pertisk-agent RSS ${rss} kB"
  done
}

echo "== agent RSS idle (CoreDNS Ready) =="
record_rss "idle"

echo "== ABI pin =="
docker exec "$CP" test -e /sys/fs/bpf/pertisk/ABI
docker exec "$WORKER" test -e /sys/fs/bpf/pertisk/ABI

echo "== socket permissions =="
mode="$(docker exec "$CP" stat -c '%a' /run/pertisk-kcni/agent.sock)"
if [[ "$mode" != "660" ]]; then
  echo "agent socket mode $mode, expected 660" >&2
  exit 1
fi
dir_mode="$(docker exec "$CP" stat -c '%a' /run/pertisk-kcni)"
if [[ "$dir_mode" != "750" ]]; then
  echo "agent socket dir mode $dir_mode, expected 750" >&2
  exit 1
fi

echo "== DaemonSet restart keeps nodes Ready =="
kx -n kube-system delete pod -l app.kubernetes.io/name=pertisk-kcni --wait=false
for _ in $(seq 1 30); do
  ready="$(kx get nodes --no-headers | awk '$2=="Ready"{c++} END{print c+0}')"
  if [[ "$ready" -lt 2 ]]; then
    echo "node Ready flapped during agent restart" >&2
    kx get nodes >&2
    exit 1
  fi
  if kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=2s >/dev/null 2>&1; then
    break
  fi
  sleep 1
done
kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
kx wait --for=condition=Ready "node/$CP" --timeout=60s
kx wait --for=condition=Ready "node/$WORKER" --timeout=60s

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

echo "== ping latency baseline =="
SAME="$(kx exec ping-a -- ping -c 10 -W 2 "$IP_A" | tail -1)"
CROSS="$(kx exec ping-a -- ping -c 10 -W 2 "$IP_B" | tail -1)"
echo "same-node $SAME"
echo "cross-node $CROSS"

echo "== TCP throughput baseline =="
kx exec ping-b -- sh -c 'dd if=/dev/zero of=/tmp/blob bs=1M count=8 && httpd -p 8080 -h /tmp'
sleep 1
START_NS="$(python3 -c 'import time; print(time.time_ns())')"
kx exec ping-a -- wget -q -O /dev/null "http://${IP_B}:8080/blob"
END_NS="$(python3 -c 'import time; print(time.time_ns())')"
python3 -c "start=${START_NS}; end=${END_NS}; ms=(end-start)/1e6; mib=8.0; secs=max((end-start)/1e9, 1e-6); print(f'cross-node 8MiB wget {ms:.1f} ms (~{mib/secs:.1f} MiB/s)')"

echo "== agent RSS with ping Pods =="
record_rss "with-pods"

echo "== soak create/delete =="
for i in $(seq 1 "$SOAK_ITERS"); do
  k apply -f - <<EOF >/dev/null
apiVersion: v1
kind: Pod
metadata:
  name: soak-a
spec:
  nodeName: $CP
  containers:
    - name: soak
      image: busybox:1.36
      command: ["sleep", "3600"]
---
apiVersion: v1
kind: Pod
metadata:
  name: soak-b
spec:
  nodeName: $WORKER
  containers:
    - name: soak
      image: busybox:1.36
      command: ["sleep", "3600"]
EOF
  kx wait --for=condition=Ready pod/soak-a --timeout=120s
  kx wait --for=condition=Ready pod/soak-b --timeout=120s
  SA="$(kx get pod soak-a -o jsonpath='{.status.podIP}')"
  SB="$(kx get pod soak-b -o jsonpath='{.status.podIP}')"
  kx exec soak-a -- ping -c 1 -W 2 "$SB" >/dev/null
  kx exec soak-b -- ping -c 1 -W 2 "$SA" >/dev/null
  k delete pod soak-a soak-b --wait=true >/dev/null
  sleep 1
  for node in "$CP" "$WORKER"; do
    veths="$(leftover_veths "$node")"
    allocs="$(docker exec "$node" bash -lc "grep -c '\"container_id\"' /var/lib/pertisk-kcni/ipam.json || true")"
    if [[ "$veths" -gt "$allocs" ]]; then
      echo "veth leak on $node after soak iter $i: veths=$veths allocations=$allocs" >&2
      exit 1
    fi
  done
done

echo "== two-node soak with Service and NetworkPolicy =="
k apply -f - <<EOF
apiVersion: v1
kind: Namespace
metadata:
  name: soak-np
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
  namespace: soak-np
spec:
  replicas: 2
  selector:
    matchLabels:
      app: web
  template:
    metadata:
      labels:
        app: web
    spec:
      containers:
        - name: web
          image: nginx:1.27-alpine
          ports:
            - containerPort: 80
---
apiVersion: v1
kind: Service
metadata:
  name: web
  namespace: soak-np
spec:
  selector:
    app: web
  ports:
    - port: 80
---
apiVersion: v1
kind: Pod
metadata:
  name: client
  namespace: soak-np
  labels:
    role: client
spec:
  nodeName: $WORKER
  containers:
    - name: client
      image: busybox:1.36
      command: ["sleep", "3600"]
---
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: web-ingress
  namespace: soak-np
spec:
  podSelector:
    matchLabels:
      app: web
  policyTypes: ["Ingress"]
  ingress:
    - from:
        - podSelector:
            matchLabels:
              role: client
      ports:
        - protocol: TCP
          port: 80
EOF
kx -n soak-np rollout status deploy/web --timeout=180s
kx -n soak-np wait --for=condition=Ready pod/client --timeout=180s
WEB_SVC="$(kx -n soak-np get svc web -o jsonpath='{.spec.clusterIP}')"
for i in $(seq 1 "$SOAK_ITERS"); do
  kx -n soak-np exec client -- wget -q -O /dev/null -T 3 "http://${WEB_SVC}"
done
kx exec ping-a -- ping -c 2 -W 2 "$IP_B" >/dev/null

k delete ns soak-np --wait=true
k delete pod ping-a ping-b --wait=true
sleep 2
for node in "$CP" "$WORKER"; do
  veths="$(leftover_veths "$node")"
  allocs="$(docker exec "$node" bash -lc "grep -c '\"container_id\"' /var/lib/pertisk-kcni/ipam.json || true")"
  if [[ "$veths" -gt "$allocs" ]]; then
    echo "leftover veth on $node: veths=$veths allocations=$allocs" >&2
    exit 1
  fi
done

echo "lab-kind-hardening: ok"
