import {
  LinkModel,
  NodeModel,
  PortModel,
  PortModelAlignment,
} from "@projectstorm/react-diagrams-core";
import type { GraphEdge, GraphNode } from "@/lib/api-types";

export const NODE_TYPE = "pertisk-node";
export const LINK_TYPE = "pertisk-link";
export const PORT_TYPE = "pertisk-port";

/** Fixed card size; the layout needs it before the DOM has measured anything. */
export const NODE_WIDTH = 208;
export const NODE_HEIGHT = 60;

export const nodeModelId = (id: string) => `node:${id}`;
export const linkModelId = (id: string) => `edge:${id}`;

export interface ViewState {
  selected: boolean;
  faded: boolean;
}

export class ServicePortModel extends PortModel {
  constructor(name: "in" | "out") {
    super({
      type: PORT_TYPE,
      name,
      alignment: name === "in" ? PortModelAlignment.LEFT : PortModelAlignment.RIGHT,
      locked: true,
    });
  }

  override canLinkToPort(): boolean {
    return false;
  }
}

export class ServiceNodeModel extends NodeModel {
  graph: GraphNode;
  view: ViewState = { selected: false, faded: false };
  readonly inPort: ServicePortModel;
  readonly outPort: ServicePortModel;

  constructor(graph: GraphNode) {
    super({ type: NODE_TYPE, id: nodeModelId(graph.id) });
    this.graph = graph;
    this.width = NODE_WIDTH;
    this.height = NODE_HEIGHT;
    this.inPort = this.addPort(new ServicePortModel("in")) as ServicePortModel;
    this.outPort = this.addPort(new ServicePortModel("out")) as ServicePortModel;
  }

  /** Widgets read `graph` and `view`, which `serialize()` does not cover. */
  override performanceTune(): boolean {
    return false;
  }
}

export class ServiceLinkModel extends LinkModel {
  graph: GraphEdge;
  width: number;
  view: ViewState = { selected: false, faded: false };

  constructor(graph: GraphEdge, width: number) {
    super({ type: LINK_TYPE, id: linkModelId(graph.id), locked: true });
    this.graph = graph;
    this.width = width;
  }

  override performanceTune(): boolean {
    return false;
  }
}
