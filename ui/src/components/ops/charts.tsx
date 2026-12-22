import { useId } from "react";
import {
  Area,
  AreaChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { formatClock } from "@/lib/format";
import { EmptyState } from "./shared";
import { LineChart as LineChartIcon } from "lucide-react";

export interface SeriesDef {
  key: string;
  name: string;
  color: string;
}

/** Time-series area chart in the template's style. Data points need a `ts_ms` field. */
export function SeriesChart<T extends { ts_ms: number }>({
  data,
  series,
  stacked = false,
  format = (v) => String(v),
  height,
  emptyLabel = "No samples in this window yet.",
}: {
  data: T[];
  series: SeriesDef[];
  stacked?: boolean;
  format?: (value: number) => string;
  height?: number;
  emptyLabel?: string;
}) {
  const uid = useId().replace(/:/g, "");
  if (!data.length) {
    return (
      <div className="usage-chart chart-empty" style={height ? { height } : undefined}>
        <EmptyState icon={LineChartIcon} title="No data">
          {emptyLabel}
        </EmptyState>
      </div>
    );
  }
  return (
    <div className="usage-chart" style={height ? { height } : undefined}>
      <ResponsiveContainer width="100%" height="100%">
        <AreaChart data={data} margin={{ top: 15, right: 8, left: 0, bottom: 0 }}>
          <defs>
            {series.map((s) => (
              <linearGradient key={s.key} id={`${uid}-${s.key}`} x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stopColor={s.color} stopOpacity={0.28} />
                <stop offset="100%" stopColor={s.color} stopOpacity={0.01} />
              </linearGradient>
            ))}
          </defs>
          <CartesianGrid vertical={false} stroke="var(--border)" strokeDasharray="3 4" />
          <XAxis
            dataKey="ts_ms"
            type="number"
            scale="time"
            domain={["dataMin", "dataMax"]}
            tickFormatter={(v: number) => formatClock(v, false)}
            axisLine={false}
            tickLine={false}
            minTickGap={50}
            tick={{ fill: "var(--muted-foreground)", fontSize: 10 }}
            dy={8}
          />
          <YAxis
            tickFormatter={(v: number) => format(v)}
            axisLine={false}
            tickLine={false}
            width={64}
            tick={{ fill: "var(--muted-foreground)", fontSize: 10 }}
          />
          <Tooltip
            cursor={{ stroke: "var(--subtle)", strokeDasharray: "4 4" }}
            content={({ active, payload, label }) =>
              active && payload?.length ? (
                <div className="chart-tooltip">
                  <strong>{formatClock(Number(label))}</strong>
                  {payload.map((p) => (
                    <div key={String(p.dataKey)}>
                      <i className="legend-dot" style={{ background: p.color }} />
                      {p.name}: <b>{format(Number(p.value))}</b>
                    </div>
                  ))}
                </div>
              ) : null
            }
          />
          {series.map((s) => (
            <Area
              key={s.key}
              isAnimationActive={false}
              name={s.name}
              type="monotone"
              dataKey={s.key}
              {...(stacked && { stackId: "stack" })}
              stroke={s.color}
              strokeWidth={2}
              fill={`url(#${uid}-${s.key})`}
              activeDot={{ r: 4, strokeWidth: 2, stroke: "var(--card)" }}
            />
          ))}
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}

export function ChartLegend({ series }: { series: SeriesDef[] }) {
  return (
    <div className="legend">
      {series.map((s) => (
        <span key={s.key}>
          <i style={{ background: s.color }} />
          {s.name}
        </span>
      ))}
    </div>
  );
}

/** Horizontal bar list for ranked counts (drops by reason, node, policy). */
export function BarList({
  items,
  format = (v) => v.toLocaleString("en-US"),
  tone = "error",
  empty = "Nothing recorded in this window.",
}: {
  items: { label: string; value: number }[];
  format?: (value: number) => string;
  tone?: "error" | "warning" | "primary";
  empty?: string;
}) {
  const max = Math.max(1, ...items.map((i) => i.value));
  if (!items.length) return <p className="bar-list-empty">{empty}</p>;
  return (
    <ul className={`bar-list tone-${tone}`}>
      {items.map((i) => (
        <li key={i.label}>
          <div className="bar-list-row">
            <span className="bar-list-label" title={i.label}>
              {i.label}
            </span>
            <span className="font-mono">{format(i.value)}</span>
          </div>
          <div className="bar-list-track">
            <i style={{ width: `${(i.value / max) * 100}%` }} />
          </div>
        </li>
      ))}
    </ul>
  );
}
