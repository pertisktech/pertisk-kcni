# Node-to-node encryption

Status: design only. Implementation is still open in [phase-11-later.md](../tasks/phase-11-later.md).

Overlay packets today are Geneve without encryption. A later cut can wrap the underlay in WireGuard or IPsec.

Constraints:

- MTU must drop by the tunnel overhead on top of the current Geneve minus 50 rule.
- Keys need rotation without dropping pinned overlay programs mid-packet for longer than a node drain.
- Encryption is optional. Overlay without encryption remains valid.

No Helm value turns encryption on until a datapath and rotation tests exist.
