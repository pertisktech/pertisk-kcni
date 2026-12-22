import { useCallback } from "react";
import { createFileRoute } from "@tanstack/react-router";
import { FlowsPage } from "@/components/pages/flows-page";
import { parseFlowSearch, type FlowSearch } from "@/lib/flows";

export const Route = createFileRoute("/flows")({
  validateSearch: (search: Record<string, unknown>): FlowSearch => parseFlowSearch(search),
  component: FlowsRoute,
});

function FlowsRoute() {
  const search = Route.useSearch();
  const navigate = Route.useNavigate();
  const onSearchChange = useCallback(
    (next: FlowSearch) => void navigate({ search: next, replace: true }),
    [navigate],
  );
  return <FlowsPage search={search} onSearchChange={onSearchChange} />;
}
