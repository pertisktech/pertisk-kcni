# Upgrade and restart

Pinned programs keep forwarding while the agent is down. Readiness tracks the new agent process, not the pins.

## ABI

The datapath ABI version lives in the pinned `ABI` map under `/sys/fs/bpf/pertisk`. The current agent expects ABI **11**.

On start the agent:

1. Loads the eBPF object and opens maps in the pin directory.
2. Reads `ABI`. Version `0` means a fresh pin dir.
3. If the pinned version differs from the agent, startup fails and logs `pinned map ABI`. Maps are not reused.

Same ABI: restart or DaemonSet upgrade reuses pins. Existing Pods keep their addresses and TC attachments. The agent reattaches missing links and reprograms peers, Services, and policy.

## Same-ABI rolling upgrade

1. Confirm the new image uses the same `MAP_ABI_VERSION`.
2. Roll the DaemonSet (`maxUnavailable: 1`). Nodes should stay Ready because kubelet still has CNI config and pins still forward.
3. After each node agent is Ready, `pertiskctl status` should show the pin path and `pertiskctl endpoints` should match live Pods.

No drain is required for a same-ABI agent upgrade.

## ABI change

Never let a new agent interpret old maps.

1. Drain or cordon one node, or accept that Pod networking on that node pauses.
2. Delete the agent Pod.
3. Remove `/sys/fs/bpf/pertisk` on the node.
4. Start the new agent so it recreates pins at the new ABI.
5. Recreate Pods on that node (or reboot the node) so CNI ADD runs again. Existing Pods keep old veths that the new maps do not know.
6. Repeat for the remaining nodes.

A cluster-wide ABI bump is a node-by-node pin wipe plus Pod recreate. Do not roll the DaemonSet alone.

## Restart

`kubectl -n kube-system delete pod -l app.kubernetes.io/name=pertisk-kcni` restarts agents. IPAM is on disk at `/var/lib/pertisk-kcni/ipam.json`. Reconcile reattaches veths that still exist.

If ADD fails because the agent is down, kubelet retries. Duplicate ADD returns the same IP.

## Readiness

`/readyz` is 200 only after eBPF load, pin, socket bind, and while `/sys/fs/bpf` is a bpf filesystem. Watch resync does not flip readiness. A missing eBPF object fails Kubernetes startup.
