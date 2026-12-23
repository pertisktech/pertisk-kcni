import { AbstractReactFactory, type GenerateWidgetEvent } from "@projectstorm/react-canvas-core";
import type { DiagramEngine } from "@projectstorm/react-diagrams-core";
import {
  LINK_TYPE,
  NODE_TYPE,
  type ServiceLinkModel,
  type ServiceNodeModel,
} from "./diagram-models";
import { ServiceLinkWidget, ServiceNodeWidget } from "./diagram-widgets";

export class ServiceNodeFactory extends AbstractReactFactory<ServiceNodeModel, DiagramEngine> {
  constructor() {
    super(NODE_TYPE);
  }

  generateReactWidget(event: GenerateWidgetEvent<ServiceNodeModel>) {
    return <ServiceNodeWidget node={event.model} engine={this.engine} />;
  }

  generateModel(): ServiceNodeModel {
    throw new Error("service map nodes are created from graph data");
  }
}

export class ServiceLinkFactory extends AbstractReactFactory<ServiceLinkModel, DiagramEngine> {
  constructor() {
    super(LINK_TYPE);
  }

  generateReactWidget(event: GenerateWidgetEvent<ServiceLinkModel>) {
    return <ServiceLinkWidget link={event.model} />;
  }

  generateModel(): ServiceLinkModel {
    throw new Error("service map links are created from graph data");
  }
}
