import { createFileRoute } from "@tanstack/react-router";
import { ClusterPage } from "@/components/pages/cluster-page";

export const Route = createFileRoute("/cluster")({
  component: ClusterPage,
});
