import { createFileRoute } from "@tanstack/react-router";
import { MapPage } from "@/components/pages/map-page";

export const Route = createFileRoute("/map")({
  component: MapPage,
});
