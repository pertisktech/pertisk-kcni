#!/usr/bin/env bash
# Phase 6–7 lab: two-node kind, Helm install, overlay ping, ClusterIP/DNS with kube-proxy off.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CLUSTER="${KIND_CLUSTER:-pertisk-kcni}"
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

contains() {
  case "$1" in
    *"$2"*) ;;
    *)
      echo "expected output to contain '$2'" >&2
      echo "$1" >&2
      exit 1
      ;;
  esac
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
  --wait --timeout 3m

kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
kx wait --for=condition=Ready "node/$CP" --timeout=180s
kx wait --for=condition=Ready "node/$WORKER" --timeout=180s
if kx -n kube-system get daemonset kube-proxy >/dev/null 2>&1; then
  echo "kube-proxy is still installed; Phase 7 requires kubeProxyMode none" >&2
  exit 1
fi
kx -n kube-system wait --for=condition=Ready pod -l k8s-app=kube-dns --timeout=180s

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

echo "== helm upgrade rolls DaemonSet; existing Pods still ping =="
KUBECONFIG="$KUBECONFIG_FILE" helm upgrade pertisk-kcni "$ROOT/deploy/helm/pertisk-kcni" \
  --namespace kube-system \
  --values "$ROOT/deploy/helm/pertisk-kcni/values.kind.yaml" \
  --set image.repository="${IMAGE%:*}" \
  --set image.tag="${IMAGE##*:}" \
  --set image.pullPolicy=Never \
  --set k8sServiceHost="$CP_IP" \
  --set k8sServicePort=6443 \
  --set config.logLevel=debug \
  --wait --timeout 3m
kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
kx exec ping-a -- ping -c 2 -W 2 "$IP_B"
kx exec ping-b -- ping -c 2 -W 2 "$IP_A"

echo "== delete pods; no leftover host veth =="
k delete pod ping-a ping-b --wait=true
sleep 2
for node in "$CP" "$WORKER"; do
  if docker exec "$node" grep -E '"pod_name": "ping-[ab]"' /var/lib/pertisk-kcni/ipam.json >/dev/null 2>&1; then
    echo "IPAM still has ping allocation on $node" >&2
    docker exec "$node" cat /var/lib/pertisk-kcni/ipam.json >&2 || true
    exit 1
  fi
  veth_count="$(docker exec "$node" bash -lc "ip -o link show | awk -F': ' '{print \$2}' | grep -c '^ptk' || true")"
  alloc_count="$(docker exec "$node" bash -lc "grep -c '\"container_id\"' /var/lib/pertisk-kcni/ipam.json || true")"
  if [[ "$veth_count" -gt "$alloc_count" ]]; then
    echo "leftover veth on $node: veths=$veth_count allocations=$alloc_count" >&2
    docker exec "$node" bash -lc "ip -o link show | grep ptk; cat /var/lib/pertisk-kcni/ipam.json" >&2 || true
    exit 1
  fi
done

echo "== ClusterIP, DNS, hairpin, scale, delete =="
k apply -f - <<EOF
apiVersion: apps/v1
kind: Deployment
metadata:
  name: hello
spec:
  replicas: 2
  selector:
    matchLabels:
      app: hello
  template:
    metadata:
      labels:
        app: hello
    spec:
      affinity:
        podAntiAffinity:
          requiredDuringSchedulingIgnoredDuringExecution:
            - labelSelector:
                matchLabels:
                  app: hello
              topologyKey: kubernetes.io/hostname
      containers:
        - name: hello
          image: busybox:1.36
          command: ["sh", "-c", "echo hello-svc >/tmp/index.html; httpd -f -p 8080 -h /tmp"]
          ports:
            - containerPort: 8080
---
apiVersion: v1
kind: Service
metadata:
  name: hello
spec:
  selector:
    app: hello
  ports:
    - port: 80
      targetPort: 8080
---
apiVersion: v1
kind: Pod
metadata:
  name: client
spec:
  nodeName: $WORKER
  containers:
    - name: client
      image: busybox:1.36
      command: ["sleep", "3600"]
EOF
kx rollout status deploy/hello --timeout=180s
kx wait --for=condition=Ready pod/client --timeout=180s
HELLO_IP="$(kx get svc hello -o jsonpath='{.spec.clusterIP}')"
echo "hello ClusterIP $HELLO_IP"
contains "$(kx exec client -- wget -q -O - "http://${HELLO_IP}")" hello-svc
kx exec client -- nslookup hello.default.svc.cluster.local
kx exec client -- nslookup kubernetes.default.svc.cluster.local
k apply -f - <<EOF
apiVersion: v1
kind: Pod
metadata:
  name: curl
spec:
  nodeName: $WORKER
  containers:
    - name: curl
      image: curlimages/curl:8.11.1
      command: ["sleep", "3600"]
EOF
kx wait --for=condition=Ready pod/curl --timeout=180s
contains "$(kx exec curl -- curl -sk --max-time 5 https://kubernetes.default.svc/version)" gitVersion

echo "== hairpin from a backend Pod =="
HELLO_POD="$(kx get pod -l app=hello -o jsonpath='{.items[0].metadata.name}')"
contains "$(kx exec "$HELLO_POD" -- wget -q -O - "http://${HELLO_IP}")" hello-svc

echo "== scale backends =="
kx scale deploy/hello --replicas=3
kx rollout status deploy/hello --timeout=180s
sleep 3
contains "$(kx exec client -- wget -q -O - "http://${HELLO_IP}")" hello-svc

echo "== agent restart rebuilds service maps =="
kx -n kube-system delete pod -l app.kubernetes.io/name=pertisk-kcni --wait=true
kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
contains "$(kx exec client -- wget -q -O - "http://${HELLO_IP}")" hello-svc
kx exec client -- nslookup hello.default.svc.cluster.local
contains "$(kx exec curl -- curl -sk --max-time 5 https://kubernetes.default.svc/version)" gitVersion

echo "== delete Service; ClusterIP stops working =="
kx delete svc hello --wait=true
sleep 2
if kx exec client -- wget -q -O - -T 2 "http://${HELLO_IP}"; then
  echo "ClusterIP still reachable after Service delete" >&2
  exit 1
fi

echo "lab-kind-helm: ok"
