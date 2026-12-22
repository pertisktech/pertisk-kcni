export type Flat = [path: string, value: string][];

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function scalar(value: unknown): string {
  if (value === null || value === undefined) return "—";
  if (typeof value === "string") return value || '""';
  return String(value);
}

/** Flattens nested JSON into dotted key/value pairs for read-only display. */
export function flatten(value: unknown, prefix = ""): Flat {
  if (Array.isArray(value)) {
    if (!value.length) return [[prefix, "[]"]];
    if (value.every((v) => !isRecord(v) && !Array.isArray(v))) {
      return [[prefix, value.map(scalar).join(", ")]];
    }
    return value.flatMap((v, i) => flatten(v, `${prefix}[${i}]`));
  }
  if (isRecord(value)) {
    const entries = Object.entries(value);
    if (!entries.length) return prefix ? [[prefix, "{}"]] : [];
    return entries.flatMap(([k, v]) => flatten(v, prefix ? `${prefix}.${k}` : k));
  }
  return [[prefix, scalar(value)]];
}

export function getRecord(value: unknown, key: string): Record<string, unknown> | undefined {
  if (!isRecord(value)) return undefined;
  const child = value[key];
  return isRecord(child) ? child : undefined;
}

export interface Condition {
  type: string;
  status: string;
  reason?: string;
  message?: string;
  lastTransitionTime?: string;
}

export function readConditions(status: Record<string, unknown> | undefined): Condition[] {
  const raw = status?.["conditions"];
  if (!Array.isArray(raw)) return [];
  return raw.filter(isRecord).map((c) => ({
    type: scalar(c["type"]),
    status: scalar(c["status"]),
    ...(typeof c["reason"] === "string" && { reason: c["reason"] }),
    ...(typeof c["message"] === "string" && { message: c["message"] }),
    ...(typeof c["lastTransitionTime"] === "string" && {
      lastTransitionTime: c["lastTransitionTime"],
    }),
  }));
}
