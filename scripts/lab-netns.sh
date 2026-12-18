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

export PERTISK_SOCKET="$SOCK"
export PERTISK_STATE_DIR="$STATE"
export PERTISK_POD_CIDR="10.244.0.0/24"
export PERTISK_LOG="info"

start_agent() {
  "$AGENT" serve >"$WORKDIR/agent.log" 2>&1 &
  AGENT_PID=$!
  for _ in $(seq 1 50); do
    if [[ -S "$SOCK" ]]; then
      return 0
    fi
    sleep 0.1
  done
  echo "agent did not create $SOCK" >&2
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
  leftovers="$(ls /sys/fs/bpf/pertisk/links | grep -v -- '-overlay$' || true)"
  if [[ -n "$leftovers" ]]; then
    echo "leftover eBPF link pins after DEL" >&2
    ls /sys/fs/bpf/pertisk/links >&2
    exit 1
  fi
fi

if ip -o link | grep -q 'ptk'; then
  echo "leftover host veth after DEL" >&2
  ip -o link | grep 'ptk' >&2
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
if ip -o link | grep -q 'ptk'; then
  echo "leftover host veth after failed ADD" >&2
  ip -o link | grep 'ptk' >&2
  exit 1
fi
if grep -q container-fail "$STATE/ipam.json" 2>/dev/null; then
  echo "IPAM still holds container-fail after failed ADD" >&2
  cat "$STATE/ipam.json" >&2
  exit 1
fi
ip netns del ptk-fail >/dev/null 2>&1 || true

echo "lab-netns: ok"
