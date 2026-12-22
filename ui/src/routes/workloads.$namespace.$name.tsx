import { createFileRoute } from "@tanstack/react-router";
import { WorkloadPage } from "@/components/pages/workload-page";

export const Route = createFileRoute("/workloads/$namespace/$name")({
  component: WorkloadRoute,
});

function WorkloadRoute() {
  const { namespace, name } = Route.useParams();
  return <WorkloadPage key={`${namespace}/${name}`} namespace={namespace} name={name} />;
}
