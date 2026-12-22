import { useCallback } from "react";
import { createFileRoute, useRouter } from "@tanstack/react-router";
import { LoginPage } from "@/components/pages/login-page";

export const Route = createFileRoute("/login")({
  validateSearch: (search: Record<string, unknown>): { next?: string } =>
    typeof search["next"] === "string" ? { next: search["next"] } : {},
  component: LoginRoute,
});

function LoginRoute() {
  const { next } = Route.useSearch();
  const router = useRouter();
  const onDone = useCallback((to: string) => router.history.replace(to), [router]);
  return <LoginPage {...(next !== undefined && { next })} onDone={onDone} />;
}
