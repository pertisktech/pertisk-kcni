import { createFileRoute } from "@tanstack/react-router";
import { DropsPage } from "@/components/pages/drops-page";

export const Route = createFileRoute("/drops")({
  component: DropsPage,
});
