import { useEffect, useState, type FormEvent } from "react";
import { ArrowRight, Check, Eye, EyeOff, KeyRound, Terminal } from "lucide-react";
import { Logo } from "@/components/brand/logo";
import { Button } from "@/components/ui/button";
import { Loading } from "@/components/ops/shared";
import { ThemeToggle } from "@/components/ops/theme";
import { useSession } from "@/components/ops/session";
import { site } from "@/config/site";
import { ApiError, api, errorMessage, safeNext } from "@/lib/api";
import { usePageTitle } from "@/hooks/use-page-title";

const highlights = [
  "Live flows observed by every node agent",
  "Service map with forwarded, mixed and denied edges",
  "Drops and policy verdicts per node and namespace",
];

export function LoginPage({ next, onDone }: { next?: string; onDone: (to: string) => void }) {
  usePageTitle("Sign in");
  const { session, refresh } = useSession();
  const [token, setToken] = useState("");
  const [show, setShow] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const target = safeNext(next);

  const done = session && (session.auth_mode === "none" || session.authenticated);
  useEffect(() => {
    if (done) onDone(target);
  }, [done, target, onDone]);

  async function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const value = token.trim();
    if (!value) {
      setError("Paste a Kubernetes bearer token.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.login(value);
      setToken("");
      await refresh();
    } catch (err) {
      setError(
        err instanceof ApiError && err.status === 401
          ? `The relay rejected this token: ${err.message}`
          : errorMessage(err),
      );
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="public-shell login-shell">
      <header className="login-header">
        <Logo />
        <ThemeToggle />
      </header>
      {!session || done ? (
        <Loading label={done ? "Redirecting…" : "Checking session…"} />
      ) : (
        <main className="auth-main">
          <div className="auth-intro">
            <span className="eyebrow">{site.name} · Cluster access</span>
            <h1>Sign in to the network console.</h1>
            <p>
              The relay authenticates you with a Kubernetes bearer token and checks access with the
              API server. The token is exchanged for an HttpOnly session cookie.
            </p>
            <ul className="auth-highlights">
              {highlights.map((h) => (
                <li key={h}>
                  <Check size={15} />
                  {h}
                </li>
              ))}
            </ul>
          </div>
          <div className="auth-form-wrap">
            <div className="demo-auth-note">
              <Terminal size={16} />
              <span>
                Create a token with{" "}
                <code className="font-mono">
                  kubectl create token &lt;serviceaccount&gt; -n &lt;ns&gt;
                </code>
              </span>
            </div>
            <form onSubmit={submit} className="auth-form">
              <label>
                <span className="auth-label">Bearer token</span>
                <div className="password-field">
                  <input
                    name="token"
                    type={show ? "text" : "password"}
                    autoComplete="off"
                    spellCheck={false}
                    placeholder="eyJhbGciOiJSUzI1NiIs…"
                    value={token}
                    onChange={(e) => setToken(e.target.value)}
                    aria-invalid={Boolean(error)}
                  />
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    aria-label={show ? "Hide token" : "Show token"}
                    onClick={() => setShow(!show)}
                  >
                    {show ? <EyeOff /> : <Eye />}
                  </Button>
                </div>
              </label>
              {error && (
                <p role="alert" className="auth-error">
                  {error}
                </p>
              )}
              <Button type="submit" size="lg" className="w-full" disabled={busy}>
                <KeyRound />
                {busy ? "Signing in…" : "Sign in"}
                <ArrowRight />
              </Button>
            </form>
          </div>
        </main>
      )}
    </div>
  );
}
