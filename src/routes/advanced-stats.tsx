import { createFileRoute } from "@tanstack/react-router";
import AdvancedStatsPage from "@/components/advanced-stats/AdvancedStatsPage";

export const Route = createFileRoute("/advanced-stats")({
  component: AdvancedStatsPage,
});
