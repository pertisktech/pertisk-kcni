import { useEffect } from "react";
import {
  Outlet,
  Link,
  createRootRoute,
  useNavigate,
  useRouter,
  useRouterState,
  type ErrorComponentProps,
} from "@tanstack/react-router";
import { ArrowLeft, RotateCcw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Loading, OpsShell } from "@/components/ops/shared";
import { ThemeProvider } from "@/components/ops/theme";
import { ScopeProvider } from "@/components/ops/scope";
import { SessionProvider, needsLogin, useSession } from "@/components/ops/session";

function NotFoundComponent() {
  return (
    <div className="status-page">
      <span className="status-page-code">404</span>
      <h1>No route to this page</h1>
      <p>The page you're looking for doesn't exist.</p>
      <div className="status-page-actions">
        <Button asChild>
          <Link to="/">
            <ArrowLeft />
            Back to overview
          </Link>
        </Button>
      </div>
    </div>
  );
}

function ErrorComponent({ error, reset }: ErrorComponentProps) {
  console.error(error);
  const router = useRouter();
  return (
    <div className="status-page">
      <span className="status-page-code">error</span>
      <h1>This page didn't load</h1>
      <p>{error instanceof Error ? error.message : "Something went wrong rendering this view."}</p>
      <div className="status-page-actions">
        <Button
          onClick={() => {
            void router.invalidate();
            reset();
          }}
        >
          <RotateCcw />
          Try again
        </Button>
        <Button asChild variant="outline">
          <a href="/">Back to overview</a>
        </Button>
      </div>
    </div>
  );
}

export const Route = createRootRoute({
  component: RootComponent,
  notFoundComponent: NotFoundComponent,
  errorComponent: ErrorComponent,
});

function RootComponent() {
  return (
    <ThemeProvider>
      <SessionProvider>
        <ScopeProvider>
          <AuthGate />
        </ScopeProvider>
      </SessionProvider>
    </ThemeProvider>
  );
}

function AuthGate() {
  const location = useRouterState({ select: (s) => s.location });
  // Rendered matches, not `location`, decide what <Outlet /> shows during a transition.
  const isLogin = useRouterState({
    select: (s) => s.matches.some((m) => m.routeId === "/login"),
  });
  const navigate = useNavigate();
  const { session, error } = useSession();
  const mustLogin = needsLogin(session);

  useEffect(() => {
    if (mustLogin && !isLogin && location.pathname !== "/login") {
      void navigate({ to: "/login", search: { next: location.href } });
    }
  }, [mustLogin, isLogin, location.pathname, location.href, navigate]);

  if (isLogin) return <Outlet />;
  if (!session && !error) return <Loading label="Connecting to relay…" />;
  if (mustLogin) return null;
  return (
    <OpsShell>
      <Outlet />
    </OpsShell>
  );
}
