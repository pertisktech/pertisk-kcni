import type { GraphNode, Identity } from "./api-types";

/** Short label for a flow endpoint identity, per the relay contract. */
export function identityLabel(id: Identity | null | undefined): string {
  if (!id) return "unknown";
  switch (id.kind) {
    case "pod":
      if (id.namespace && (id.workload ?? id.name)) {
        return `${id.namespace}/${id.workload ?? id.name}`;
      }
      return id.name ?? id.ip;
    case "service":
      return `svc ${id.namespace ?? "?"}/${id.name ?? id.ip}`;
    case "node":
      return `node ${id.name ?? id.ip}`;
    case "world":
      return `world ${id.ip}`;
    case "host":
      return `host ${id.ip}`;
    default:
      return id.ip || "unknown";
  }
}

/** Workload route params for a pod identity with a namespace, else null. */
export function identityWorkload(
  id: Identity | null | undefined,
): { namespace: string; name: string } | null {
  if (!id || id.kind !== "pod" || !id.namespace) return null;
  const name = id.workload ?? id.name;
  return name ? { namespace: id.namespace, name } : null;
}

/** Graph node id for an identity (`wl:ns/name`, `svc:ns/name`, `node:name`, `world`, `host:ip`). */
export function identityNodeId(id: Identity): string | null {
  switch (id.kind) {
    case "pod": {
      const wl = identityWorkload(id);
      return wl ? `wl:${wl.namespace}/${wl.name}` : null;
    }
    case "service":
      return id.namespace && id.name ? `svc:${id.namespace}/${id.name}` : null;
    case "node":
      return id.name ? `node:${id.name}` : null;
    case "world":
      return "world";
    case "host":
      return `host:${id.ip}`;
    default:
      return null;
  }
}

/** Parses a workload graph node id (`wl:ns/name`). */
export function parseWorkloadNodeId(id: string): { namespace: string; name: string } | null {
  if (!id.startsWith("wl:")) return null;
  const rest = id.slice(3);
  const slash = rest.indexOf("/");
  if (slash <= 0 || slash === rest.length - 1) return null;
  return { namespace: rest.slice(0, slash), name: rest.slice(slash + 1) };
}

/** Workload route params for a graph node, if it is a workload. */
export function graphNodeWorkload(node: GraphNode): { namespace: string; name: string } | null {
  if (node.kind !== "workload") return null;
  if (node.namespace && node.name) return { namespace: node.namespace, name: node.name };
  return parseWorkloadNodeId(node.id);
}
