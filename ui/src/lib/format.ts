const BYTE_UNITS = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];

/** Human byte size using binary units: 1536 → "1.5 KiB". */
export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return "—";
  const sign = bytes < 0 ? "-" : "";
  let value = Math.abs(bytes);
  let unit = 0;
  while (value >= 1024 && unit < BYTE_UNITS.length - 1) {
    value /= 1024;
    unit++;
  }
  const text = unit === 0 ? String(Math.round(value)) : value.toFixed(value >= 100 ? 0 : 1);
  return `${sign}${text} ${BYTE_UNITS[unit]}`;
}

/** Byte rate: 2048 → "2.0 KiB/s". */
export function formatBytesRate(bytesPerSecond: number | null | undefined): string {
  const text = formatBytes(bytesPerSecond);
  return text === "—" ? text : `${text}/s`;
}

/** Rate with one decimal: 3.14159 → "3.1"; rates under 0.1 keep two significant digits. */
export function formatRate(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  if (value > 0 && value < 0.1) {
    return value.toLocaleString("en-US", { maximumSignificantDigits: 2 });
  }
  return value.toLocaleString("en-US", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
}

/** Integer with thousands separators. */
export function formatNumber(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  return Math.round(value).toLocaleString("en-US");
}

/** Ratio 0..1 → "12.5%". */
export function formatPercent(ratio: number | null | undefined, digits = 1): string {
  if (ratio === null || ratio === undefined || !Number.isFinite(ratio)) return "—";
  return `${(ratio * 100).toFixed(digits)}%`;
}

/** Relative time: "just now", "12s ago", "5m ago", "3h ago", "2d ago". */
export function formatRelative(tsMs: number, nowMs: number = Date.now()): string {
  if (!Number.isFinite(tsMs) || tsMs <= 0) return "—";
  const diff = Math.round((nowMs - tsMs) / 1000);
  // Small negative differences come from relay/browser clock skew or a stale `now`.
  if (diff < 2) return "just now";
  if (diff < 60) return `${diff}s ago`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return `${Math.floor(diff / 86400)}d ago`;
}

/** Absolute local timestamp with milliseconds, for tooltips and CSV. */
export function formatAbsolute(tsMs: number): string {
  if (!Number.isFinite(tsMs) || tsMs <= 0) return "—";
  const d = new Date(tsMs);
  const pad = (n: number, w = 2) => String(n).padStart(w, "0");
  return (
    `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ` +
    `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`
  );
}

/** Clock time HH:MM:SS for table cells and chart axes. */
export function formatClock(tsMs: number, seconds = true): string {
  if (!Number.isFinite(tsMs) || tsMs <= 0) return "—";
  const d = new Date(tsMs);
  const pad = (n: number) => String(n).padStart(2, "0");
  const base = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  return seconds ? `${base}:${pad(d.getSeconds())}` : base;
}

/** "ip:port", bracketing IPv6 addresses. */
export function formatHostPort(ip: string, port?: number): string {
  if (port === undefined || port === 0) return ip;
  return ip.includes(":") ? `[${ip}]:${port}` : `${ip}:${port}`;
}
