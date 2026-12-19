#!/usr/bin/env bash
# Phase 13 lab: dual-stack kind, both families ping/TCP, ClusterIP, IPv6 ipBlock, agent restart.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CLUSTER="${KIND_CLUSTER:-pertisk-kcni-dual}"
IMAGE="${PERTISK_IMAGE:-pertisk-kcni:dev}"
SKIP_BUILD="${SKIP_BUILD:-0}"

CP="${CLUSTER}-control-plane"
WORKER="${CLUSTER}-worker"

k() {
  docker exec -i "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf "$@"
}
kx() {
  docker exec "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf "$@"
}

wait_ok() {
  local desc="$1"
  shift
  local i
  for i in $(seq 1 30); do
    if "$@" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
  done
  echo "timed out waiting for success: $desc" >&2
  "$@" >&2 || true
  exit 1
}

wait_fail() {
  local desc="$1"
  shift
  local i
  for i in $(seq 1 20); do
    if ! "$@" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
  done
  echo "timed out waiting for failure: $desc" >&2
  exit 1
}

pod_ip() {
  local name="$1"
  local family="$2"
  kx get pod "$name" -o json | python3 -c '
import json,sys
family=sys.argv[1]
pod=json.load(sys.stdin)
for item in pod.get("status",{}).get("podIPs") or []:
    ip=item.get("ip","")
    if family=="4" and ":" not in ip:
        print(ip)
        raise SystemExit(0)
    if family=="6" and ":" in ip:
        print(ip)
        raise SystemExit(0)
raise SystemExit("missing IPv%s for %s" % (family, pod.get("metadata",{}).get("name")))
' "$family"
}

if [[ "$SKIP_BUILD" != "1" ]]; then
  docker build -f "$ROOT/docker/Dockerfile" -t "$IMAGE" "$ROOT"
fi

kind delete cluster --name "$CLUSTER" >/dev/null 2>&1 || true
kind create cluster --config "$ROOT/deploy/kind/kind-dual.yaml"
kind load docker-image "$IMAGE" --name "$CLUSTER"

KUBECONFIG_FILE="$(mktemp)"
trap 'rm -f "$KUBECONFIG_FILE"' EXIT
kind get kubeconfig --name "$CLUSTER" > "$KUBECONFIG_FILE"

CP_IP="$(docker exec "$CP" hostname -I | awk '{print $1}')"
for crd in "$ROOT"/deploy/crds/*.yaml; do
  k apply -f - < "$crd"
done
kx wait --for=condition=Established crd/kcniclusters.kcni.pertisk.tech crd/kcniloadbalancerpools.kcni.pertisk.tech crd/kcnil2announcementpolicies.kcni.pertisk.tech --timeout=60s
KUBECONFIG="$KUBECONFIG_FILE" helm upgrade --install pertisk-kcni "$ROOT/deploy/helm/pertisk-kcni" \
  --namespace kube-system \
  --values "$ROOT/deploy/helm/pertisk-kcni/values.kind-dual.yaml" \
  --set image.repository="${IMAGE%:*}" \
  --set image.tag="${IMAGE##*:}" \
  --set image.pullPolicy=Never \
  --set k8sServiceHost="$CP_IP" \
  --set k8sServicePort=6443 \
  --wait --timeout 3m

kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
kx wait --for=condition=Ready "node/$CP" --timeout=180s
kx wait --for=condition=Ready "node/$WORKER" --timeout=180s
kx -n kube-system wait --for=condition=Ready pod -l k8s-app=kube-dns --timeout=180s

echo "== node podCIDRs =="
kx get node "$CP" -o json | python3 -c '
import json,sys
n=json.load(sys.stdin)
cidrs=n.get("spec",{}).get("podCIDRs") or []
assert any("." in c for c in cidrs), cidrs
assert any(":" in c for c in cidrs), cidrs
print(cidrs)
'

k apply -f - <<'EOF'
apiVersion: v1
kind: Pod
metadata:
  name: dual-a
  labels:
    app: dual-a
spec:
  nodeName: pertisk-kcni-dual-control-plane
  containers:
    - name: pause
      image: busybox:1.36
      command: ["sleep", "3600"]
---
apiVersion: v1
kind: Pod
metadata:
  name: dual-b
  labels:
    app: dual-b
spec:
  nodeName: pertisk-kcni-dual-worker
  containers:
    - name: pause
      image: busybox:1.36
      command: ["sleep", "3600"]
---
apiVersion: v1
kind: Pod
metadata:
  name: dual-c
  labels:
    app: dual-c
spec:
  nodeName: pertisk-kcni-dual-control-plane
  containers:
    - name: pause
      image: busybox:1.36
      command: ["sleep", "3600"]
EOF

kx wait --for=condition=Ready pod/dual-a pod/dual-b pod/dual-c --timeout=180s

A4="$(pod_ip dual-a 4)"
A6="$(pod_ip dual-a 6)"
B4="$(pod_ip dual-b 4)"
B6="$(pod_ip dual-b 6)"
C4="$(pod_ip dual-c 4)"
C6="$(pod_ip dual-c 6)"
echo "dual-a $A4 $A6"
echo "dual-b $B4 $B6"
echo "dual-c $C4 $C6"

echo "== same-node ping =="
wait_ok "same-node ipv4" kx exec dual-a -- ping -c 2 -W 2 "$C4"
wait_ok "same-node ipv6" kx exec dual-a -- ping -6 -c 2 -W 2 "$C6"

echo "== cross-node ping/TCP =="
wait_ok "cross-node ipv4" kx exec dual-a -- ping -c 2 -W 2 "$B4"
wait_ok "cross-node ipv6" kx exec dual-a -- ping -6 -c 2 -W 2 "$B6"
docker exec -d "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf exec dual-b -- \
  sh -c 'nc -l -p 18080 >/tmp/v4'
docker exec -d "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf exec dual-b -- \
  sh -c 'nc -l -p 18081 >/tmp/v6'
sleep 1
kx exec dual-a -- sh -c "echo hi-v4 | nc -w 3 $B4 18080" || true
kx exec dual-a -- sh -c "echo hi-v6 | nc -w 3 $B6 18081" || true
wait_ok "cross-node tcp ipv4" kx exec dual-b -- grep -q hi-v4 /tmp/v4
wait_ok "cross-node tcp ipv6" kx exec dual-b -- grep -q hi-v6 /tmp/v6

echo "== dual-stack ClusterIP =="
k apply -f - <<'EOF'
apiVersion: v1
kind: Service
metadata:
  name: dual-web
spec:
  ipFamilyPolicy: RequireDualStack
  selector:
    app: dual-b
  ports:
    - port: 80
      targetPort: 8080
EOF
docker exec -d "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf exec dual-b -- \
  sh -c 'nc -l -p 8080 >/tmp/svc'
sleep 1
SVC4="$(kx get svc dual-web -o json | python3 -c 'import json,sys; s=json.load(sys.stdin); print([i for i in s["spec"]["clusterIPs"] if ":" not in i][0])')"
SVC6="$(kx get svc dual-web -o json | python3 -c 'import json,sys; s=json.load(sys.stdin); print([i for i in s["spec"]["clusterIPs"] if ":" in i][0])')"
kx exec dual-a -- sh -c "echo hi-svc4 | nc -w 3 $SVC4 80" || true
wait_ok "clusterip ipv4" kx exec dual-b -- grep -q hi-svc4 /tmp/svc
docker exec -d "$CP" kubectl --kubeconfig /etc/kubernetes/admin.conf exec dual-b -- \
  sh -c 'nc -l -p 8080 >/tmp/svc6'
sleep 1
kx exec dual-a -- sh -c "echo hi-svc6 | nc -w 3 $SVC6 80" || true
wait_ok "clusterip ipv6" kx exec dual-b -- grep -q hi-svc6 /tmp/svc6

echo "== IPv6 NetworkPolicy ipBlock =="
k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: allow-a-v6
spec:
  podSelector:
    matchLabels:
      app: dual-b
  policyTypes: ["Ingress"]
  ingress:
    - from:
        - ipBlock:
            cidr: ${A6}/128
EOF
wait_ok "policy allow ipv6" kx exec dual-a -- ping -6 -c 2 -W 2 "$B6"
wait_fail "policy deny ipv6" kx exec dual-c -- ping -6 -c 1 -W 2 "$B6"
kx delete networkpolicy allow-a-v6 --wait=true
wait_ok "policy delete restores ipv6" kx exec dual-c -- ping -6 -c 2 -W 2 "$B6"

echo "== agent restart =="
kx -n kube-system delete pod -l app.kubernetes.io/name=pertisk-kcni --wait=true
kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
wait_ok "restart ipv4" kx exec dual-a -- ping -c 2 -W 2 "$B4"
wait_ok "restart ipv6" kx exec dual-a -- ping -6 -c 2 -W 2 "$B6"

echo "dual-stack lab passed"
