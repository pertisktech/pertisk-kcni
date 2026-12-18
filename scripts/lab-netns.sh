#!/usr/bin/env bash
# Phase 2-4 lab: CNI ADD/DEL/CHECK, eBPF pins, same-node ping/TCP in two netns.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
AGENT="${PERTISK_AGENT:-$ROOT/target/debug/pertisk-agent}"
CNI="${PERTISK_CNI:-$ROOT/target/debug/pertisk-cni}"
CTL="${PERTISKCTL:-$ROOT/target/debug/pertiskctl}"
WORKDIR="${PERTISK_LAB_DIR:-/tmp/pertisk-kcni-lab}"
SOCK="$WORKDIR/agent.sock"
STATE="$WORKDIR/state"

if [[ "$(uname -s)" != "Linux" ]]; then
  echo "lab-netns.sh requires Linux" >&2
  exit 1
fi

if [[ "$(id -u)" -ne 0 ]]; then
  echo "lab-netns.sh requires root" >&2
  exit 1
fi

host_veths() {
  ip -o link | awk -F': ' '{print $2}' | cut -d@ -f1 | grep -E '^ptk[0-9a-f]{12}$' || true
}

if [[ -z "${PERTISK_EBPF_OBJECT:-}" ]]; then
  for cand in \
    "$ROOT/target/ebpf/bpfel-unknown-none/release/pertisk-ebpf" \
    "$ROOT/target/linux/debug/pertisk-ebpf" \
    "/usr/lib/pertisk-kcni/pertisk-ebpf"
  do
    if [[ -f "$cand" ]]; then
      export PERTISK_EBPF_OBJECT="$cand"
      break
    fi
  done
fi

if [[ ! -d /sys/fs/bpf ]]; then
  mkdir -p /sys/fs/bpf
fi
if ! mountpoint -q /sys/fs/bpf 2>/dev/null; then
  mount -t bpf bpffs /sys/fs/bpf
fi

cleanup() {
  set +e
  ip netns del ptk-a >/dev/null 2>&1
  ip netns del ptk-b >/dev/null 2>&1
  ip netns del ptk-fail >/dev/null 2>&1
  ip netns del ptk-gone >/dev/null 2>&1
  ip netns del ptk-check >/dev/null 2>&1
  ip netns del ptk-gc-a >/dev/null 2>&1
  ip netns del ptk-gc-b >/dev/null 2>&1
  ip netns del ptk-c1 >/dev/null 2>&1
  ip netns del ptk-c2 >/dev/null 2>&1
  ip netns del ptk-retry >/dev/null 2>&1
  ip netns del ptk-wan >/dev/null 2>&1
  ip link del veth-wan >/dev/null 2>&1
  for i in 1 2 3 4 5 x; do
    ip netns del "ptk-full-$i" >/dev/null 2>&1
  done
  if [[ -n "${AGENT_PID:-}" ]]; then
    kill "$AGENT_PID" >/dev/null 2>&1
    wait "$AGENT_PID" >/dev/null 2>&1
  fi
}
trap cleanup EXIT

rm -rf "$WORKDIR" /sys/fs/bpf/pertisk
mkdir -p "$STATE"
ip netns add ptk-a
ip netns add ptk-b
ip netns add ptk-wan
ip link add veth-wan type veth peer name wan0
ip link set wan0 netns ptk-wan
ip addr add 192.0.2.2/24 dev veth-wan
ip link set veth-wan up
ip netns exec ptk-wan ip addr add 192.0.2.1/24 dev wan0
ip netns exec ptk-wan ip link set wan0 up
ip netns exec ptk-wan ip link set lo up
ip netns exec ptk-wan ip route add default via 192.0.2.2
sysctl -w net.ipv4.ip_forward=1 >/dev/null
sysctl -w net.ipv4.conf.veth-wan.rp_filter=0 >/dev/null
sysctl -w net.ipv4.conf.all.rp_filter=0 >/dev/null

export PERTISK_SOCKET="$SOCK"
export PERTISK_STATE_DIR="$STATE"
export PERTISK_POD_CIDR="10.244.0.0/24"
export PERTISK_LOG="info"

start_agent() {
  rm -f "$SOCK"
  "$AGENT" serve >"$WORKDIR/agent.log" 2>&1 &
  AGENT_PID=$!
  for _ in $(seq 1 50); do
    if [[ -S "$SOCK" ]] && CNI_COMMAND=STATUS CNI_PATH=/opt/cni/bin "$CNI" >/dev/null 2>&1 <<'EOF'
{"cniVersion":"1.1.0","name":"pertisk-kcni","type":"pertisk-cni"}
EOF
    then
      return 0
    fi
    sleep 0.1
  done
  echo "agent did not become ready on $SOCK" >&2
  cat "$WORKDIR/agent.log" >&2
  exit 1
}

start_agent

cni() {
  local cmd="$1" cid="$2" ns="$3"
  CNI_COMMAND="$cmd" \
    CNI_CONTAINERID="$cid" \
    CNI_NETNS="$ns" \
    CNI_IFNAME=eth0 \
    CNI_PATH=/opt/cni/bin \
    "$CNI" <<'EOF'
{"cniVersion":"1.0.0","name":"pertisk-kcni","type":"pertisk-cni"}
EOF
}

echo "== VERSION =="
CNI_COMMAND=VERSION "$CNI"

echo "== ADD a =="
cni ADD container-a /var/run/netns/ptk-a
echo "== ADD b =="
cni ADD container-b /var/run/netns/ptk-b

echo "== CHECK =="
cni CHECK container-a /var/run/netns/ptk-a
cni CHECK container-b /var/run/netns/ptk-b

echo "== eBPF pins =="
if [[ -n "${PERTISK_EBPF_OBJECT:-}" ]]; then
  ls /sys/fs/bpf/pertisk /sys/fs/bpf/pertisk/progs /sys/fs/bpf/pertisk/links
  test -e /sys/fs/bpf/pertisk/ENDPOINTS
  test -e /sys/fs/bpf/pertisk/ABI
  test -e /sys/fs/bpf/pertisk/NODECFG
  if [[ -x "$CTL" ]]; then
    "$CTL" status
    "$CTL" endpoints
  fi
fi

echo "== ping a -> b =="
IP_A="$(ip netns exec ptk-a ip -4 -o addr show eth0 | awk '{print $4}' | cut -d/ -f1)"
IP_B="$(ip netns exec ptk-b ip -4 -o addr show eth0 | awk '{print $4}' | cut -d/ -f1)"
echo "pod A $IP_A  pod B $IP_B"
ip netns exec ptk-a ping -c 2 -W 2 "$IP_B"
ip netns exec ptk-b ping -c 2 -W 2 "$IP_A"

echo "== masquerade to a remote netns =="
ip netns exec ptk-a ping -c 2 -W 2 192.0.2.1
if command -v tcpdump >/dev/null 2>&1; then
  ip netns exec ptk-wan timeout 3 tcpdump -n -c 1 icmp >/tmp/pertisk-masq.out 2>/dev/null &
  TCPDUMP_PID=$!
  sleep 0.2
  ip netns exec ptk-a ping -c 1 -W 2 192.0.2.1 >/dev/null
  wait "$TCPDUMP_PID" || true
  grep -q '192.0.2.2 > 192.0.2.1' /tmp/pertisk-masq.out
fi

echo "== TCP a -> b =="
if command -v nc >/dev/null 2>&1; then
  ip netns exec ptk-b nc -l -p 18080 >/tmp/pertisk-nc.out &
  NC_PID=$!
  sleep 0.2
  echo pertisk-tcp | ip netns exec ptk-a nc -w 2 "$IP_B" 18080
  wait "$NC_PID" || true
  grep -q pertisk-tcp /tmp/pertisk-nc.out
elif command -v python3 >/dev/null 2>&1; then
  ip netns exec ptk-b python3 - <<'PY' &
import socket
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("0.0.0.0", 18080)); s.listen(1)
c, _ = s.accept(); data = c.recv(64); open("/tmp/pertisk-nc.out","wb").write(data); c.close(); s.close()
PY
  PY_PID=$!
  sleep 0.2
  ip netns exec ptk-a python3 - <<PY
import socket
s = socket.create_connection(("${IP_B}", 18080), 2)
s.sendall(b"pertisk-tcp")
s.close()
PY
  wait "$PY_PID"
  grep -q pertisk-tcp /tmp/pertisk-nc.out
else
  echo "need nc or python3 for the TCP lab" >&2
  exit 1
fi

echo "== counters =="
if [[ -x "$CTL" && -n "${PERTISK_EBPF_OBJECT:-}" ]]; then
  PASS="$("$CTL" status | sed -n 's/.*"pass_count": \([0-9][0-9]*\).*/\1/p')"
  if [[ -z "$PASS" || "$PASS" -le 0 ]]; then
    echo "pass_count did not move" >&2
    "$CTL" status >&2
    exit 1
  fi
fi

echo "== duplicate ADD a =="
cni ADD container-a /var/run/netns/ptk-a >/dev/null

echo "== CNI exit leaves pins =="
if [[ -d /sys/fs/bpf/pertisk/links ]]; then
  test -n "$(ls -A /sys/fs/bpf/pertisk/links)"
fi

echo "== restart agent; existing netns still ping =="
kill "$AGENT_PID"
wait "$AGENT_PID" || true
AGENT_PID=""
start_agent
ip netns exec ptk-a ping -c 2 -W 2 "$IP_B"

echo "== delete a; b cannot reach old IP =="
cni DEL container-a /var/run/netns/ptk-a
if ip netns exec ptk-b ping -c 1 -W 1 "$IP_A"; then
  echo "deleted endpoint still reachable" >&2
  exit 1
fi

echo "== DEL =="
cni DEL container-b /var/run/netns/ptk-b
cni DEL container-a /var/run/netns/ptk-a

if [[ -d /sys/fs/bpf/pertisk/links ]]; then
  leftovers="$(ls /sys/fs/bpf/pertisk/links | grep -Ev -- '-(overlay|uplink|uplink-eg)$' || true)"
  if [[ -n "$leftovers" ]]; then
    echo "leftover eBPF link pins after DEL" >&2
    ls /sys/fs/bpf/pertisk/links >&2
    exit 1
  fi
fi

if [[ -n "$(host_veths)" ]]; then
  echo "leftover host veth after DEL" >&2
  host_veths >&2
  exit 1
fi

echo "== failed ADD does not leak veth =="
ip netns add ptk-fail
set +e
CNI_COMMAND=ADD \
  CNI_CONTAINERID=container-fail \
  CNI_NETNS=/var/run/netns/does-not-exist \
  CNI_IFNAME=eth0 \
  CNI_PATH=/opt/cni/bin \
  "$CNI" <<'EOF'
{"cniVersion":"1.0.0","name":"pertisk-kcni","type":"pertisk-cni"}
EOF
fail_rc=$?
set -e
if [[ "$fail_rc" -eq 0 ]]; then
  echo "ADD against missing netns unexpectedly succeeded" >&2
  exit 1
fi
if [[ -n "$(host_veths)" ]]; then
  echo "leftover host veth after failed ADD" >&2
  host_veths >&2
  exit 1
fi
if grep -q container-fail "$STATE/ipam.json" 2>/dev/null; then
  echo "IPAM still holds container-fail after failed ADD" >&2
  cat "$STATE/ipam.json" >&2
  exit 1
fi
ip netns del ptk-fail >/dev/null 2>&1 || true

echo "== STATUS =="
CNI_COMMAND=STATUS CNI_PATH=/opt/cni/bin "$CNI" <<'EOF'
{"cniVersion":"1.1.0","name":"pertisk-kcni","type":"pertisk-cni"}
EOF

echo "== socket is root-only =="
mode="$(stat -c '%a' "$SOCK")"
if [[ "$mode" != "660" ]]; then
  echo "agent socket mode $mode, expected 660" >&2
  exit 1
fi

echo "== DEL with netns already gone =="
ip netns add ptk-gone
cni ADD container-gone /var/run/netns/ptk-gone >/dev/null
ip netns del ptk-gone
cni DEL container-gone ""

echo "== CHECK fails when host veth is missing =="
ip netns add ptk-check
cni ADD container-check /var/run/netns/ptk-check >/dev/null
HOST_VETH="$(host_veths | head -n 1)"
if [[ -z "$HOST_VETH" ]]; then
  echo "host veth missing after ADD" >&2
  exit 1
fi
ip link del "$HOST_VETH"
set +e
cni CHECK container-check /var/run/netns/ptk-check >/dev/null
check_rc=$?
set -e
if [[ "$check_rc" -eq 0 ]]; then
  echo "CHECK succeeded after host veth delete" >&2
  exit 1
fi
cni DEL container-check /var/run/netns/ptk-check
ip netns del ptk-check >/dev/null 2>&1 || true

echo "== GC removes attachments missing from the valid list =="
ip netns add ptk-gc-a
ip netns add ptk-gc-b
cni ADD container-gc-a /var/run/netns/ptk-gc-a >/dev/null
cni ADD container-gc-b /var/run/netns/ptk-gc-b >/dev/null
CNI_COMMAND=GC CNI_PATH=/opt/cni/bin "$CNI" <<'EOF'
{"cniVersion":"1.1.0","name":"pertisk-kcni","type":"pertisk-cni","cni.dev/valid-attachments":[{"containerID":"container-gc-a","ifname":"eth0"}]}
EOF
if grep -q container-gc-b "$STATE/ipam.json"; then
  echo "GC left container-gc-b allocated" >&2
  cat "$STATE/ipam.json" >&2
  exit 1
fi
cni DEL container-gc-a /var/run/netns/ptk-gc-a
ip netns del ptk-gc-a >/dev/null 2>&1 || true
ip netns del ptk-gc-b >/dev/null 2>&1 || true

echo "== concurrent ADD =="
ip netns add ptk-c1
ip netns add ptk-c2
cni ADD container-c1 /var/run/netns/ptk-c1 >/dev/null &
p1=$!
cni ADD container-c2 /var/run/netns/ptk-c2 >/dev/null &
p2=$!
wait "$p1"
wait "$p2"
IP_C1="$(ip netns exec ptk-c1 ip -4 -o addr show eth0 | awk '{print $4}' | cut -d/ -f1)"
IP_C2="$(ip netns exec ptk-c2 ip -4 -o addr show eth0 | awk '{print $4}' | cut -d/ -f1)"
if [[ "$IP_C1" == "$IP_C2" ]]; then
  echo "concurrent ADD assigned the same IP" >&2
  exit 1
fi
cni DEL container-c1 /var/run/netns/ptk-c1
cni DEL container-c2 /var/run/netns/ptk-c2
ip netns del ptk-c1
ip netns del ptk-c2

echo "== kill agent during ADD; retry succeeds =="
ip netns add ptk-retry
kill "$AGENT_PID"
wait "$AGENT_PID" || true
AGENT_PID=""
set +e
cni ADD container-retry /var/run/netns/ptk-retry >/dev/null
retry_rc=$?
set -e
if [[ "$retry_rc" -eq 0 ]]; then
  echo "ADD succeeded while agent was down" >&2
  exit 1
fi
start_agent
cni ADD container-retry /var/run/netns/ptk-retry >/dev/null
cni CHECK container-retry /var/run/netns/ptk-retry
cni DEL container-retry /var/run/netns/ptk-retry
ip netns del ptk-retry

echo "== fill IPAM; ADD fails closed; release recovers =="
kill "$AGENT_PID"
wait "$AGENT_PID" || true
AGENT_PID=""
rm -f "$STATE/ipam.json"
export PERTISK_POD_CIDR="10.244.0.0/29"
start_agent
for i in 1 2 3 4 5; do
  ip netns add "ptk-full-$i"
  cni ADD "container-full-$i" "/var/run/netns/ptk-full-$i" >/dev/null
done
ip netns add ptk-full-x
set +e
FULL_ERR="$(cni ADD container-full-x /var/run/netns/ptk-full-x 2>&1)"
full_rc=$?
set -e
if [[ "$full_rc" -eq 0 ]]; then
  echo "ADD succeeded after IPAM exhaustion" >&2
  exit 1
fi
case "$FULL_ERR" in
  *"address pool exhausted"*|*"Exhausted"*|*"exhausted"*) ;;
  *)
    echo "expected IPAM exhaustion error, got: $FULL_ERR" >&2
    exit 1
    ;;
esac
cni DEL container-full-1 /var/run/netns/ptk-full-1
cni ADD container-full-x /var/run/netns/ptk-full-x >/dev/null
for i in 2 3 4 5; do
  cni DEL "container-full-$i" "/var/run/netns/ptk-full-$i"
  ip netns del "ptk-full-$i"
done
cni DEL container-full-x /var/run/netns/ptk-full-x
ip netns del ptk-full-1
ip netns del ptk-full-x

echo "lab-netns: ok"
