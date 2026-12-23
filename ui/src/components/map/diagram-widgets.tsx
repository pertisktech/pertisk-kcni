import { PortWidget, type DiagramEngine } from "@projectstorm/react-diagrams-core";
import { KindIcon } from "@/components/ops/shared";
import { formatBytesRate } from "@/lib/format";
import { edgeLabel, linkGeometry, nodeDisplayLabel } from "@/lib/graph-style";
import { cn } from "@/lib/utils";
import {
  NODE_HEIGHT,
  NODE_WIDTH,
  type ServiceLinkModel,
  type ServiceNodeModel,
} from "./diagram-models";

function nodeSubtitle(node: ServiceNodeModel["graph"]): string {
  return [node.namespace, node.workload_kind ?? node.kind].filter(Boolean).join(" · ");
}

export function ServiceNodeWidget({
  node,
  engine,
}: {
  node: ServiceNodeModel;
  engine: DiagramEngine;
}) {
  const g = node.graph;
  const label = nodeDisplayLabel(g);
  return (
    <div
      className={cn(
        "sg-node",
        `health-${g.health}`,
        node.view.selected && "is-selected",
        node.view.faded && "is-faded",
      )}
      style={{ width: NODE_WIDTH, height: NODE_HEIGHT }}
      title={`${label}\n${g.kind} · ${g.health}`}
    >
      <PortWidget engine={engine} port={node.inPort} className="sg-port sg-port-in" />
      <KindIcon kind={g.kind} size={16} />
      <div className="sg-node-text">
        <strong>{label}</strong>
        <small>{nodeSubtitle(g)}</small>
      </div>
      <span className="sg-node-rate numeric">{formatBytesRate(g.bytes_per_s)}</span>
      <i className="sg-node-health" aria-label={g.health} />
      <PortWidget engine={engine} port={node.outPort} className="sg-port sg-port-out" />
    </div>
  );
}

export function ServiceLinkWidget({ link }: { link: ServiceLinkModel }) {
  const source = link.getSourcePort();
  const target = link.getTargetPort();
  if (!source || !target) return null;
  // Port DOM measurements go stale under CSS transforms such as page
  // transitions; the card size is fixed, so derive anchors from positions.
  const s = source.getNode();
  const t = target.getNode();
  const from = { x: s.getX() + NODE_WIDTH, y: s.getY() + NODE_HEIGHT / 2 };
  const to = { x: t.getX(), y: t.getY() + NODE_HEIGHT / 2 };
  const { path, mid, angle } = linkGeometry(from, to);
  const label = edgeLabel(link.graph);
  const labelWidth = label.length * 6.2 + 12;
  const arrow = 6 + link.width;
  return (
    <g
      className={cn(
        "sg-link",
        `verdict-${link.graph.verdict}`,
        link.view.selected && "is-selected",
        link.view.faded && "is-faded",
      )}
    >
      <path className="sg-link-hit" d={path} />
      <path className="sg-link-glow" d={path} strokeWidth={link.width + 6} />
      <path className="sg-link-line" d={path} strokeWidth={link.width} />
      <path className="sg-link-flow" d={path} strokeWidth={Math.max(1.2, link.width / 2.5)} />
      <polygon
        className="sg-link-arrow"
        points={`0,0 ${-arrow},${-arrow / 2} ${-arrow},${arrow / 2}`}
        transform={`translate(${to.x},${to.y}) rotate(${(angle * 180) / Math.PI})`}
      />
      <g className="sg-link-label" transform={`translate(${mid.x},${mid.y})`}>
        <rect x={-labelWidth / 2} y={-9} width={labelWidth} height={18} rx={9} />
        <text textAnchor="middle" dominantBaseline="central">
          {label}
        </text>
      </g>
    </g>
  );
}
