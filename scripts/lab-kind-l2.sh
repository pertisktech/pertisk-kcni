#!/usr/bin/env bash
# Phase 14 lab: LoadBalancer VIP IPAM, L2 announcement, NodePort, failover, VIP release.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CLUSTER="${KIND_CLUSTER:-pertisk-kcni}"
IMAGE="${PERTISK_IMAGE:-pertisk-kcni:dev}"
SKIP_BUILD="${SKIP_BUILD:-0}"
CLIENT="pertisk-l2-client"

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
  for i in $(seq 1 40); do
    if "$@" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
  done
  echo "timed out waiting for success: $desc" >&2
  "$@" >&2 || true
  exit 1
}

http_get() {
  docker exec "$CLIENT" wget -q -T 3 -O - "$1"
}

vip_of() {
  kx get svc "$1" -o jsonpath='{.status.loadBalancer.ingress[0].ip}'
}

cleanup() {
  docker rm -f "$CLIENT" >/dev/null 2>&1 || true
  rm -f "${KUBECONFIG_FILE:-}"
}
trap cleanup EXIT

if [[ "$SKIP_BUILD" != "1" ]]; then
  docker build -f "$ROOT/docker/Dockerfile" -t "$IMAGE" "$ROOT"
fi

kind delete cluster --name "$CLUSTER" >/dev/null 2>&1 || true
kind create cluster --config "$ROOT/deploy/kind/kind.yaml"
kind load docker-image "$IMAGE" --name "$CLUSTER"

KUBECONFIG_FILE="$(mktemp)"
kind get kubeconfig --name "$CLUSTER" > "$KUBECONFIG_FILE"

CP_IP="$(kx get node "$CP" -o jsonpath='{.status.addresses[?(@.type=="InternalIP")].address}')"
WORKER_IP="$(kx get node "$WORKER" -o jsonpath='{.status.addresses[?(@.type=="InternalIP")].address}')"
PREFIX="$(echo "$WORKER_IP" | awk -F. '{print $1"."$2"."$3}')"
POOL_CIDR="${PREFIX}.240/29"
VIP_HINT="${PREFIX}.241"

for crd in "$ROOT"/deploy/crds/*.yaml; do
  k apply -f - < "$crd"
done
kx wait --for=condition=Established \
  crd/kcniclusters.kcni.pertisk.tech \
  crd/kcniloadbalancerpools.kcni.pertisk.tech \
  crd/kcnil2announcementpolicies.kcni.pertisk.tech \
  --timeout=60s

KUBECONFIG="$KUBECONFIG_FILE" helm upgrade --install pertisk-kcni "$ROOT/deploy/helm/pertisk-kcni" \
  --namespace kube-system \
  --values "$ROOT/deploy/helm/pertisk-kcni/values.kind.yaml" \
  --set image.repository="${IMAGE%:*}" \
  --set image.tag="${IMAGE##*:}" \
  --set image.pullPolicy=Never \
  --set k8sServiceHost="$CP_IP" \
  --set k8sServicePort=6443 \
  --set config.l2Announcements=true \
  --wait --timeout 3m

kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s
kx wait --for=condition=Ready "node/$CP" --timeout=180s
kx wait --for=condition=Ready "node/$WORKER" --timeout=180s
kx -n kube-system wait --for=condition=Ready pod -l k8s-app=kube-dns --timeout=180s
kx get kc default -o jsonpath='{.spec.l2Announcements}' | grep -q true
# Failover stops the worker. Allow a backend to land on the control-plane.
kx taint nodes "$CP" node-role.kubernetes.io/control-plane:NoSchedule- >/dev/null || true

k apply -f - <<EOF
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniLoadBalancerPool
metadata:
  name: lan
spec:
  cidrs:
    - "${POOL_CIDR}"
  autoAssign: true
---
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniL2AnnouncementPolicy
metadata:
  name: lan
spec:
  serviceSelector: {}
  nodeSelector: {}
  interfaces:
    - "^eth[0-9]+"
  loadBalancerIPs: true
  externalIPs: false
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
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
          image: busybox:1.36
          command: ["sh", "-c", "mkdir -p /www && echo pertisk-l2 >/www/index.html && httpd -f -p 8080 -h /www"]
          ports:
            - containerPort: 8080
---
apiVersion: v1
kind: Service
metadata:
  name: web
spec:
  type: LoadBalancer
  selector:
    app: web
  ports:
    - port: 80
      targetPort: 8080
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web2
spec:
  replicas: 1
  selector:
    matchLabels:
      app: web2
  template:
    metadata:
      labels:
        app: web2
    spec:
      containers:
        - name: web
          image: busybox:1.36
          command: ["sh", "-c", "mkdir -p /www && echo pertisk-l2-b >/www/index.html && httpd -f -p 8080 -h /www"]
---
apiVersion: v1
kind: Service
metadata:
  name: web2
spec:
  type: LoadBalancer
  selector:
    app: web2
  ports:
    - port: 80
      targetPort: 8080
EOF

kx rollout status deploy/web --timeout=180s
kx rollout status deploy/web2 --timeout=180s
if ! kx get pods -l app=web --field-selector "spec.nodeName=$CP" --no-headers | grep -q .; then
  kx scale deploy/web --replicas=3
  kx rollout status deploy/web --timeout=180s
fi
wait_ok "web backend on control-plane" bash -c "docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf get pods -l app=web --field-selector spec.nodeName=$CP --no-headers | grep -q ."

wait_ok "web VIP assigned" bash -c "test -n \"\$(docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf get svc web -o jsonpath='{.status.loadBalancer.ingress[0].ip}')\""
wait_ok "web2 VIP assigned" bash -c "test -n \"\$(docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf get svc web2 -o jsonpath='{.status.loadBalancer.ingress[0].ip}')\""

VIP="$(vip_of web)"
VIP2="$(vip_of web2)"
echo "VIPs: web=$VIP web2=$VIP2 pool=$POOL_CIDR hint=$VIP_HINT"
if [[ "$VIP" == "$VIP2" ]]; then
  echo "two Services received the same VIP" >&2
  exit 1
fi

KIND_NET="$(docker inspect "$CP" --format '{{range $k, $v := .NetworkSettings.Networks}}{{$k}}{{end}}')"
docker rm -f "$CLIENT" >/dev/null 2>&1 || true
docker run -d --name "$CLIENT" --network "$KIND_NET" busybox:1.36 sleep 3600 >/dev/null

wait_ok "client reaches web VIP" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$VIP/ | grep -q pertisk-l2"
wait_ok "client reaches second VIP on the same port" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$VIP2/ | grep -q pertisk-l2-b"

# Remote backends: announce on the control-plane while every web Pod runs on the worker.
k apply -f - <<EOF
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniL2AnnouncementPolicy
metadata:
  name: lan
spec:
  serviceSelector: {}
  nodeSelector:
    matchExpressions:
      - key: node-role.kubernetes.io/control-plane
        operator: Exists
  interfaces:
    - "^eth[0-9]+"
  loadBalancerIPs: true
EOF
kx patch deploy web --type merge -p "{\"spec\":{\"template\":{\"spec\":{\"nodeSelector\":{\"kubernetes.io/hostname\":\"$WORKER\"}}}}}"
kx rollout status deploy/web --timeout=180s
wait_ok "web backends only on worker" bash -c "test \"\$(docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf get pods -l app=web --field-selector spec.nodeName=$CP --no-headers | wc -l | tr -d ' ')\" = 0"
wait_ok "control-plane holds VIP for remote backends" bash -c "test \"\$(docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf -n kube-system get lease kcni-l2-default-web-ipv4 -o jsonpath='{.spec.holderIdentity}')\" = '$CP'"
wait_ok "client reaches VIP through a remote backend" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$VIP/ | grep -q pertisk-l2"
NODEPORT="$(kx get svc web -o jsonpath='{.spec.ports[0].nodePort}')"
wait_ok "NodePort on control-plane reaches remote backend" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$CP_IP:$NODEPORT/ | grep -q pertisk-l2"

# hostNetwork backend on the VIP holder, like an ingress controller.
# Uplink SNAT to the node IP would make src == dst and the kernel drops it.
k apply -f - <<EOF
apiVersion: apps/v1
kind: Deployment
metadata:
  name: hostweb
spec:
  replicas: 1
  selector:
    matchLabels:
      app: hostweb
  template:
    metadata:
      labels:
        app: hostweb
    spec:
      hostNetwork: true
      nodeSelector:
        kubernetes.io/hostname: "$CP"
      tolerations:
        - operator: Exists
      containers:
        - name: web
          image: busybox:1.36
          command: ["sh", "-c", "mkdir -p /www && echo pertisk-l2-host >/www/index.html && httpd -f -p 18080 -h /www"]
          ports:
            - name: http
              containerPort: 18080
---
apiVersion: v1
kind: Service
metadata:
  name: hostweb
spec:
  type: LoadBalancer
  selector:
    app: hostweb
  ports:
    - name: http
      port: 80
      targetPort: http
EOF
kx rollout status deploy/hostweb --timeout=180s
wait_ok "hostweb VIP assigned" bash -c "test -n \"\$(docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf get svc hostweb -o jsonpath='{.status.loadBalancer.ingress[0].ip}')\""
HOSTVIP="$(vip_of hostweb)"
wait_ok "control-plane holds hostweb VIP" bash -c "test \"\$(docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf -n kube-system get lease kcni-l2-default-hostweb-ipv4 -o jsonpath='{.spec.holderIdentity}')\" = '$CP'"
wait_ok "client reaches VIP through a local hostNetwork backend" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$HOSTVIP/ | grep -q pertisk-l2-host"
HOSTPORT="$(kx get svc hostweb -o jsonpath='{.spec.ports[0].nodePort}')"
wait_ok "NodePort reaches a local hostNetwork backend" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$CP_IP:$HOSTPORT/ | grep -q pertisk-l2-host"
wait_ok "NodePort on worker reaches a remote hostNetwork backend" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$WORKER_IP:$HOSTPORT/ | grep -q pertisk-l2-host"
kx delete deploy hostweb --wait=true
kx delete svc hostweb --wait=true
kx patch deploy web --type json -p '[{"op":"remove","path":"/spec/template/spec/nodeSelector"}]'
kx rollout status deploy/web --timeout=180s
k apply -f - <<EOF
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniL2AnnouncementPolicy
metadata:
  name: lan
spec:
  serviceSelector: {}
  nodeSelector: {}
  interfaces:
    - "^eth[0-9]+"
  loadBalancerIPs: true
EOF
if ! kx get pods -l app=web --field-selector "spec.nodeName=$CP" --no-headers | grep -q .; then
  kx scale deploy/web --replicas=3
  kx rollout status deploy/web --timeout=180s
fi
wait_ok "web backend on control-plane after remote test" bash -c "docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf get pods -l app=web --field-selector spec.nodeName=$CP --no-headers | grep -q ."

NODEPORT="$(kx get svc web -o jsonpath='{.spec.ports[0].nodePort}')"
wait_ok "NodePort on worker" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$WORKER_IP:$NODEPORT/ | grep -q pertisk-l2"

wait_ok "IPv4 VIP lease exists" kx -n kube-system get lease "kcni-l2-default-web-ipv4"
HOLDER="$(kx -n kube-system get lease "kcni-l2-default-web-ipv4" -o jsonpath='{.spec.holderIdentity}')"
if [[ -z "$HOLDER" ]]; then
  echo "VIP lease has no holder" >&2
  exit 1
fi

k apply -f - <<EOF
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniL2AnnouncementPolicy
metadata:
  name: lan
spec:
  serviceSelector: {}
  nodeSelector:
    matchExpressions:
      - key: node-role.kubernetes.io/control-plane
        operator: DoesNotExist
  interfaces:
    - "^eth[0-9]+"
  loadBalancerIPs: true
EOF
wait_ok "nodeSelector moves announcement to worker" bash -c "test \"\$(docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf -n kube-system get lease kcni-l2-default-web-ipv4 -o jsonpath='{.spec.holderIdentity}')\" = '$WORKER'"
wait_ok "VIP still reachable with worker-only policy" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$VIP/ | grep -q pertisk-l2"

k apply -f - <<EOF
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniL2AnnouncementPolicy
metadata:
  name: lan
spec:
  serviceSelector: {}
  nodeSelector: {}
  interfaces:
    - "^eth[0-9]+"
  loadBalancerIPs: true
EOF
sleep 3

echo "stopping leader $WORKER"
docker stop "$WORKER" >/dev/null
wait_ok "VIP recovers after leader stop" bash -c "docker exec $CLIENT wget -q -T 3 -O - http://$VIP/ | grep -q pertisk-l2"
NEW_HOLDER="$(kx -n kube-system get lease "kcni-l2-default-web-ipv4" -o jsonpath='{.spec.holderIdentity}')"
if [[ "$NEW_HOLDER" != "$CP" ]]; then
  echo "expected control-plane to take the VIP lease, got '$NEW_HOLDER'" >&2
  docker start "$WORKER" >/dev/null || true
  exit 1
fi
docker start "$WORKER" >/dev/null
kx wait --for=condition=Ready "node/$WORKER" --timeout=180s
kx -n kube-system rollout status daemonset/pertisk-kcni --timeout=180s

kx delete svc web web2 --wait=true
wait_ok "VIP released from Service status" bash -c "! docker exec $CP kubectl --kubeconfig /etc/kubernetes/admin.conf get svc web >/dev/null 2>&1"
sleep 6
if docker exec "$CP" ip -4 addr show | grep -q "$VIP"; then
  echo "VIP $VIP is still assigned on the control-plane" >&2
  exit 1
fi
if docker exec "$WORKER" ip -4 addr show | grep -q "$VIP"; then
  echo "VIP $VIP is still assigned on the worker" >&2
  exit 1
fi

echo "lab-kind-l2: ok"
