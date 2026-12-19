#!/usr/bin/env bash
# Phase 6–9 lab: two-node kind, Helm install, overlay ping, ClusterIP/DNS, NetworkPolicy, metrics/CLI.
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

ctl() {
  local node="$1"
  shift
  local pod out i
  pod="$(kx -n kube-system get pod -l app.kubernetes.io/name=pertisk-kcni --field-selector "spec.nodeName=${node}" -o jsonpath='{.items[0].metadata.name}')"
  for i in $(seq 1 8); do
    if out="$(kx -n kube-system exec "$pod" -- pertiskctl "$@")" && [[ -n "$out" ]]; then
      printf '%s\n' "$out"
      return 0
    fi
    sleep 1
  done
  echo "pertiskctl $* failed on $node" >&2
  return 1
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

wait_ok() {
  local desc="$1"
  shift
  local i
  for i in $(seq 1 20); do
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
for crd in "$ROOT"/deploy/crds/*.yaml; do
  k apply -f - < "$crd"
done
kx wait --for=condition=Established crd/kcniclusters.kcni.pertisk.tech crd/kcninodes.kcni.pertisk.tech crd/kcniendpoints.kcni.pertisk.tech crd/kcninetworkpolicies.kcni.pertisk.tech crd/kcniclusterwidenetworkpolicies.kcni.pertisk.tech crd/kcniloadbalancerpools.kcni.pertisk.tech crd/kcnil2announcementpolicies.kcni.pertisk.tech --timeout=60s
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
if kx -n kube-system get daemonset kube-proxy >/dev/null 2>&1; then
  echo "kube-proxy is still installed; Phase 7 requires kubeProxyMode none" >&2
  exit 1
fi
kx -n kube-system wait --for=condition=Ready pod -l k8s-app=kube-dns --timeout=180s

scrape_metrics() {
  local node="$1"
  local i out
  for i in $(seq 1 10); do
    if out="$(docker exec "$node" bash -lc 'exec 3<>/dev/tcp/127.0.0.1/9962; printf "GET /metrics HTTP/1.0\r\nHost: localhost\r\n\r\n" >&3; cat <&3' 2>/dev/null)" && [[ -n "$out" ]]; then
      printf '%s' "$out"
      return 0
    fi
    sleep 1
  done
  echo "metrics scrape failed on $node" >&2
  return 1
}

echo "== metrics and CLI =="
kx -n kube-system get svc pertisk-kcni
METRICS="$(scrape_metrics "$CP")"
contains "$METRICS" "pertisk_endpoints"
contains "$METRICS" "pertisk_ipam_allocated"
contains "$METRICS" "pertisk_overlay_peers"
STATUS="$(ctl "$CP" status)"
contains "$STATUS" "pod_cidr"
contains "$STATUS" "\"ready\": true"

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

echo "== masquerade Pod egress off cluster =="
GW="$(docker exec "$CP" bash -lc "ip route | awk '/default/ {print \$3; exit}'")"
kx exec ping-a -- ping -c 2 -W 3 "$GW"
kx exec ping-b -- ping -c 2 -W 3 "$GW"

echo "== Wave 1 CRDs =="
kx get crd kcniclusters.kcni.pertisk.tech kcninodes.kcni.pertisk.tech kcniendpoints.kcni.pertisk.tech
kx get kc default
wait_ok "KcniNode objects" bash -c "test \"\$(docker exec \"$CP\" kubectl --kubeconfig /etc/kubernetes/admin.conf get kn --no-headers | wc -l)\" -ge 2"
KN="$(kx get kn -o json)"
contains "$KN" "DatapathReady"
wait_ok "KcniEndpoint ping-a" kx -n default get ke ping-a
KE_A="$(kx -n default get ke ping-a -o jsonpath='{.status.podIP}')"
test "$KE_A" = "$IP_A"

EP_A="$(ctl "$CP" endpoints)"
contains "$EP_A" "$IP_A"
MAPS_A="$(ctl "$CP" maps)"
contains "$MAPS_A" "$IP_A"
SVC_METRICS="$(kx exec ping-a -- wget -q -O - "http://pertisk-kcni.kube-system.svc:9962/metrics")"
contains "$SVC_METRICS" "pertisk_service_backends"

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
wait_ok "KcniNode republish after agent restart" kx get kn "$CP"
wait_ok "KcniEndpoint republish after agent restart" kx -n default get ke ping-a
KUBECONFIG="$KUBECONFIG_FILE" helm upgrade pertisk-kcni "$ROOT/deploy/helm/pertisk-kcni" \
  --namespace kube-system \
  --values "$ROOT/deploy/helm/pertisk-kcni/values.kind.yaml" \
  --set image.repository="${IMAGE%:*}" \
  --set image.tag="${IMAGE##*:}" \
  --set image.pullPolicy=Never \
  --set k8sServiceHost="$CP_IP" \
  --set k8sServicePort=6443 \
  --set prometheus.enabled=true \
  --set config.mtu=1400 \
  --reuse-values \
  --wait --timeout 3m
NEWGEN="$(kx get kc default -o jsonpath='{.metadata.generation}')"
wait_ok "agents observe KcniCluster generation" bash -c "test \"\$(docker exec \"$CP\" kubectl --kubeconfig /etc/kubernetes/admin.conf get kc default -o jsonpath='{.status.observedGeneration}')\" -ge \"$NEWGEN\""

echo "== delete pods; no leftover host veth =="
k delete pod ping-a ping-b --wait=true
wait_fail "KcniEndpoint ping-a deleted" kx -n default get ke ping-a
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
          preferredDuringSchedulingIgnoredDuringExecution:
            - weight: 100
              podAffinityTerm:
                labelSelector:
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

echo "== NetworkPolicy allow/deny =="
k delete ns np-src np-dst --ignore-not-found --wait=true
k apply -f - <<EOF
apiVersion: v1
kind: Namespace
metadata:
  name: np-dst
  labels:
    team: dst
---
apiVersion: v1
kind: Namespace
metadata:
  name: np-src
  labels:
    team: src
---
apiVersion: v1
kind: Pod
metadata:
  name: web
  namespace: np-dst
  labels:
    app: web
spec:
  nodeName: $CP
  containers:
    - name: web
      image: busybox:1.36
      command: ["sh", "-c", "echo policy-web >/tmp/index.html; httpd -f -p 80 -h /tmp"]
      ports:
        - name: http
          containerPort: 80
---
apiVersion: v1
kind: Service
metadata:
  name: web
  namespace: np-dst
spec:
  selector:
    app: web
  ports:
    - port: 80
      targetPort: 80
---
apiVersion: v1
kind: Pod
metadata:
  name: frontend
  namespace: np-dst
  labels:
    role: frontend
spec:
  nodeName: $WORKER
  containers:
    - name: frontend
      image: busybox:1.36
      command: ["sleep", "3600"]
---
apiVersion: v1
kind: Pod
metadata:
  name: stranger
  namespace: np-src
  labels:
    role: stranger
spec:
  nodeName: $WORKER
  containers:
    - name: stranger
      image: busybox:1.36
      command: ["sleep", "3600"]
EOF
kx -n np-dst wait --for=condition=Ready pod/web --timeout=180s
kx -n np-dst wait --for=condition=Ready pod/frontend --timeout=180s
kx -n np-src wait --for=condition=Ready pod/stranger --timeout=180s
WEB_IP="$(kx -n np-dst get pod web -o jsonpath='{.status.podIP}')"
FRONTEND_IP="$(kx -n np-dst get pod frontend -o jsonpath='{.status.podIP}')"
STRANGER_IP="$(kx -n np-src get pod stranger -o jsonpath='{.status.podIP}')"
WEB_SVC="$(kx -n np-dst get svc web -o jsonpath='{.spec.clusterIP}')"
HELLO_POD_IP="$(kx get pod -l app=hello -o jsonpath='{.items[0].status.podIP}')"

echo "default allow: frontend $FRONTEND_IP and stranger $STRANGER_IP -> web $WEB_IP"
kx -n np-dst exec frontend -- ping -c 2 -W 2 "$WEB_IP"
kx -n np-src exec stranger -- ping -c 2 -W 2 "$WEB_IP"
kx exec client -- ping -c 2 -W 2 "$HELLO_POD_IP"

k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: web-ingress
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      app: web
  policyTypes: ["Ingress"]
EOF
wait_fail "ingress default deny from stranger" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"
wait_fail "ingress default deny from frontend" kx -n np-dst exec frontend -- ping -c 1 -W 1 "$WEB_IP"
kx exec client -- ping -c 2 -W 2 "$HELLO_POD_IP"

k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: web-ingress
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      app: web
  policyTypes: ["Ingress"]
  ingress:
    - from:
        - podSelector:
            matchLabels:
              role: frontend
EOF
wait_ok "allow labeled frontend" kx -n np-dst exec frontend -- ping -c 1 -W 2 "$WEB_IP"
wait_fail "stranger still denied" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"

k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: web-ingress
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      app: web
  policyTypes: ["Ingress"]
  ingress:
    - from:
        - podSelector:
            matchLabels:
              role: frontend
      ports:
        - protocol: TCP
          port: 80
EOF
wait_ok "TCP 80 allowed" kx -n np-dst exec frontend -- wget -q -O - -T 2 "http://${WEB_IP}"
wait_fail "ICMP denied by TCP-only rule" kx -n np-dst exec frontend -- ping -c 1 -W 1 "$WEB_IP"

k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: web-ingress
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      app: web
  policyTypes: ["Ingress"]
  ingress:
    - from:
        - ipBlock:
            cidr: ${FRONTEND_IP}/32
EOF
wait_ok "ipBlock allow frontend" kx -n np-dst exec frontend -- ping -c 1 -W 2 "$WEB_IP"
wait_fail "ipBlock denies stranger" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"

k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: web-ingress
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      app: web
  policyTypes: ["Ingress"]
  ingress:
    - from:
        - ipBlock:
            cidr: 10.244.0.0/16
            except:
              - ${FRONTEND_IP}/32
EOF
wait_fail "ipBlock except frontend" kx -n np-dst exec frontend -- ping -c 1 -W 1 "$WEB_IP"
wait_ok "ipBlock except still allows stranger" kx -n np-src exec stranger -- ping -c 1 -W 2 "$WEB_IP"

echo "== egress policy with ingress left open =="
kx -n np-dst delete networkpolicy web-ingress --wait=true
wait_ok "ingress restored before egress tests" kx -n np-dst exec frontend -- ping -c 1 -W 2 "$WEB_IP"

k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: frontend-egress
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      role: frontend
  policyTypes: ["Egress"]
EOF
wait_fail "egress default deny to web" kx -n np-dst exec frontend -- wget -q -O - -T 2 "http://${WEB_IP}"
wait_fail "egress default deny DNS" kx -n np-dst exec frontend -- nslookup kubernetes.default.svc.cluster.local

k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: frontend-egress
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      role: frontend
  policyTypes: ["Egress"]
  egress:
    - to:
        - namespaceSelector:
            matchLabels:
              kubernetes.io/metadata.name: kube-system
      ports:
        - protocol: UDP
          port: 53
        - protocol: TCP
          port: 53
    - to:
        - podSelector:
            matchLabels:
              app: web
      ports:
        - protocol: TCP
          port: 80
EOF
wait_ok "egress DNS allowed" kx -n np-dst exec frontend -- nslookup kubernetes.default.svc.cluster.local
wait_ok "egress to web Pod allowed" kx -n np-dst exec frontend -- wget -q -O - -T 2 "http://${WEB_IP}"
wait_ok "egress to web Service allowed" kx -n np-dst exec frontend -- wget -q -O - -T 2 "http://${WEB_SVC}"
wait_fail "egress to stranger still denied" kx -n np-dst exec frontend -- ping -c 1 -W 1 "$STRANGER_IP"

echo "== agent restart keeps NetworkPolicy =="
k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: web-ingress
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      app: web
  policyTypes: ["Ingress"]
EOF
wait_fail "ingress deny before restart" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"
kx -n kube-system delete pod -l app.kubernetes.io/name=pertisk-kcni --wait=true
kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
wait_fail "deny survives restart" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"
wait_ok "egress DNS allow survives restart" kx -n np-dst exec frontend -- nslookup kubernetes.default.svc.cluster.local

echo "== delete policy restores traffic =="
kx -n np-dst delete networkpolicy web-ingress frontend-egress --wait=true
wait_ok "ingress restored" kx -n np-src exec stranger -- ping -c 1 -W 2 "$WEB_IP"
wait_ok "egress restored" kx -n np-dst exec frontend -- ping -c 1 -W 2 "$STRANGER_IP"

echo "== policy drop is visible in metrics, drops, and policy dump =="
k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: web-default-deny
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      app: web
  policyTypes: ["Ingress"]
EOF
wait_fail "observe default deny" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"
sleep 1
POLICY_DUMP=""
DROPS_ALL=""
for node in "$CP" "$WORKER"; do
  POLICY_DUMP="${POLICY_DUMP}$(ctl "$node" policy "$WEB_IP")"
  DROPS_ALL="${DROPS_ALL}$(ctl "$node" drops)"
done
contains "$POLICY_DUMP" "policy_flags"
contains "$DROPS_ALL" "policy"
DENY_METRICS="$(scrape_metrics "$CP")$(scrape_metrics "$WORKER")"
contains "$DENY_METRICS" "pertisk_policy_denies_total"
contains "$DENY_METRICS" 'pertisk_drops_total{reason="policy"}'
kx -n np-dst delete networkpolicy web-default-deny --wait=true
wait_ok "observe deny removed" kx -n np-src exec stranger -- ping -c 1 -W 2 "$WEB_IP"

echo "== Wave 2 policy CRDs =="
k apply -f - <<EOF
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniNetworkPolicy
metadata:
  name: web-ingress
  namespace: np-dst
spec:
  endpointSelector:
    matchLabels:
      app: web
  ingress: []
EOF
wait_fail "knp default deny stranger" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"
wait_fail "knp default deny frontend" kx -n np-dst exec frontend -- ping -c 1 -W 1 "$WEB_IP"
k apply -f - <<EOF
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniNetworkPolicy
metadata:
  name: web-ingress
  namespace: np-dst
spec:
  endpointSelector:
    matchLabels:
      app: web
  ingress:
    - fromEndpoints:
        - matchLabels:
            role: frontend
EOF
wait_ok "knp allow frontend" kx -n np-dst exec frontend -- ping -c 1 -W 2 "$WEB_IP"
wait_fail "knp still denies stranger" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"
k apply -f - <<EOF
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: web-deny
  namespace: np-dst
spec:
  podSelector:
    matchLabels:
      app: web
  policyTypes: ["Ingress"]
EOF
wait_ok "NetworkPolicy deny still allows frontend via knp" kx -n np-dst exec frontend -- ping -c 1 -W 2 "$WEB_IP"
wait_fail "mix still denies stranger" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"
kx -n np-dst delete networkpolicy web-deny --wait=true
kx -n np-dst delete kcninetworkpolicy web-ingress --wait=true
wait_ok "knp removed restores traffic" kx -n np-src exec stranger -- ping -c 1 -W 2 "$WEB_IP"
k apply -f - <<EOF
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniClusterwideNetworkPolicy
metadata:
  name: web-default-deny
spec:
  endpointSelector:
    matchLabels:
      app: web
  ingress: []
EOF
wait_fail "kcnp default deny stranger" kx -n np-src exec stranger -- ping -c 1 -W 1 "$WEB_IP"
wait_fail "kcnp default deny frontend" kx -n np-dst exec frontend -- ping -c 1 -W 1 "$WEB_IP"
kx delete kcniclusterwidenetworkpolicy web-default-deny --wait=true
wait_ok "kcnp removed restores traffic" kx -n np-src exec stranger -- ping -c 1 -W 2 "$WEB_IP"

k delete ns np-src np-dst --wait=true

echo "== ConfigMap fallback without CRDs =="
KUBECONFIG="$KUBECONFIG_FILE" helm uninstall pertisk-kcni --namespace kube-system --wait
kx delete crd kcniclusters.kcni.pertisk.tech kcninodes.kcni.pertisk.tech kcniendpoints.kcni.pertisk.tech kcninetworkpolicies.kcni.pertisk.tech kcniclusterwidenetworkpolicies.kcni.pertisk.tech --wait=true
KUBECONFIG="$KUBECONFIG_FILE" helm upgrade --install pertisk-kcni "$ROOT/deploy/helm/pertisk-kcni" \
  --namespace kube-system \
  --values "$ROOT/deploy/helm/pertisk-kcni/values.kind.yaml" \
  --set image.repository="${IMAGE%:*}" \
  --set image.tag="${IMAGE##*:}" \
  --set image.pullPolicy=Never \
  --set k8sServiceHost="$CP_IP" \
  --set k8sServicePort=6443 \
  --set crds.createCluster=false \
  --skip-crds \
  --wait --timeout 3m
kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
kx wait --for=condition=Ready "node/$CP" --timeout=180s
kx wait --for=condition=Ready "node/$WORKER" --timeout=180s
k apply -f - <<EOF
apiVersion: v1
kind: Pod
metadata:
  name: fallback-a
spec:
  nodeName: $CP
  containers:
    - name: ping
      image: busybox:1.37
      command: ["sleep", "120"]
---
apiVersion: v1
kind: Pod
metadata:
  name: fallback-b
spec:
  nodeName: $WORKER
  containers:
    - name: ping
      image: busybox:1.37
      command: ["sleep", "120"]
EOF
kx wait --for=condition=Ready pod/fallback-a --timeout=180s
kx wait --for=condition=Ready pod/fallback-b --timeout=180s
FB_B="$(kx get pod fallback-b -o jsonpath='{.status.podIP}')"
kx exec fallback-a -- ping -c 2 -W 2 "$FB_B"
echo "lab-kind-helm: ok"
