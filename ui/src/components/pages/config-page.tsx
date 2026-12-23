import { useState, type ReactNode } from "react";
import { Check, Copy, FileCog, TriangleAlert } from "lucide-react";
import { EmptyState, Loading, PageHeading, QueryError, UpdatedAt } from "@/components/ops/shared";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";
import type { ConfigMapResult } from "@/lib/api-types";
import { usePoll } from "@/hooks/use-poll";
import { usePageTitle } from "@/hooks/use-page-title";

const RELEASE_FIELDS: [key: string, label: string][] = [
  ["release", "Release"],
  ["namespace", "Namespace"],
  ["revision", "Revision"],
  ["chart", "Chart"],
  ["chartVersion", "Chart version"],
  ["appVersion", "App version"],
];

function CopyButton({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <Button
      size="sm"
      variant="outline"
      aria-label={label}
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(text);
          setCopied(true);
          setTimeout(() => setCopied(false), 1500);
        } catch {
          /* Clipboard access can be blocked by the browser. */
        }
      }}
    >
      {copied ? <Check /> : <Copy />}
      {copied ? "Copied" : "Copy"}
    </Button>
  );
}

function ReadError({ result, name }: { result: ConfigMapResult; name: string }) {
  return (
    <EmptyState icon={TriangleAlert} title={`Cannot read ConfigMap ${name}`}>
      <span className="font-mono text-xs">{result.error}</span>
    </EmptyState>
  );
}

function Section({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: ReactNode;
}) {
  return (
    <section className="settings-section">
      <div>
        <h2>{title}</h2>
        <p>{description}</p>
      </div>
      <div className="min-w-0">{children}</div>
    </section>
  );
}

export function ConfigPage() {
  usePageTitle("Helm config");
  const { data, error, loading, updatedAt, refresh } = usePoll(
    "config",
    (signal) => api.config(signal),
    30000,
  );
  const helm = data?.helm.data;
  const values = helm?.["values.yaml"];
  const agent = data?.agent_config.data;
  const agentRows = Object.entries(agent ?? {})
    .filter(([, v]) => !v.includes("\n"))
    .sort(([a], [b]) => a.localeCompare(b));
  const agentFiles = Object.entries(agent ?? {}).filter(([, v]) => v.includes("\n"));

  return (
    <>
      <PageHeading
        title="Helm config"
        description="Chart release, effective values and the agent settings rendered from them. Read-only."
        actions={<UpdatedAt ts={updatedAt} loading={loading} />}
      />
      <QueryError error={error} onRetry={refresh} />
      {!data ? (
        !error && <Loading />
      ) : (
        <>
          <Section title="Release" description={`Helm release in namespace ${data.namespace}.`}>
            {data.helm.error ? (
              <ReadError result={data.helm} name="pertisk-kcni-helm" />
            ) : helm ? (
              <dl className="kv-list">
                {RELEASE_FIELDS.filter(([k]) => helm[k]).map(([k, label]) => (
                  <div key={k}>
                    <dt>{label}</dt>
                    <dd className="font-mono">{helm[k]}</dd>
                  </div>
                ))}
              </dl>
            ) : (
              <EmptyState icon={FileCog} title="No Helm release metadata">
                The <span className="font-mono">pertisk-kcni-helm</span> ConfigMap is missing.
                Install or upgrade with a current chart to record the release and its values.
              </EmptyState>
            )}
          </Section>
          <Section
            title="Agent settings"
            description="pertisk-kcni-config, the ConfigMap the node agents read at startup."
          >
            {data.agent_config.error ? (
              <ReadError result={data.agent_config} name="pertisk-kcni-config" />
            ) : agent ? (
              <>
                <dl className="kv-list">
                  {agentRows.map(([k, v]) => (
                    <div key={k}>
                      <dt className="font-mono">{k}</dt>
                      <dd className="font-mono">{v === "" ? "—" : v}</dd>
                    </div>
                  ))}
                </dl>
                {agentFiles.map(([k, v]) => (
                  <div key={k} className="mt-4">
                    <div className="section-heading">
                      <h3 className="font-mono text-sm">{k}</h3>
                      <CopyButton text={v} label={`Copy ${k}`} />
                    </div>
                    <pre className="code-block code-small">{v}</pre>
                  </div>
                ))}
              </>
            ) : (
              <p className="text-muted-foreground text-sm">ConfigMap not found.</p>
            )}
          </Section>
          {values !== undefined && (
            <Section
              title="Values"
              description="Effective chart values (defaults merged with overrides)."
            >
              <div className="section-heading">
                <h3 className="font-mono text-sm">values.yaml</h3>
                <CopyButton text={values} label="Copy values.yaml" />
              </div>
              <pre className="code-block code-small config-values">{values}</pre>
            </Section>
          )}
        </>
      )}
    </>
  );
}
