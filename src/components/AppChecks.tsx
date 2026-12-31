import { useQuery } from "@tanstack/react-query";
import { CircleCheck, RotateCw, TriangleExclamationPoint } from "lucide-react";
import { api, type Preflight } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { t, T, useT } from "../lib/i18n";
import { countFindings, type NetFinding } from "../lib/netdiag";
import { FindingsList } from "./NetDiag";
import { Section } from "./Section";
import { Banner, Button, EmptyState, SkeletonRows } from "./ui";
import { useAssist } from "./ai/useAssist";

/** What preflight looks at, in the words the empty state uses. */
const nothingFound = (name: string) =>
  t(
    "appChecks.clean",
    "Nothing in {{name}}'s compose file should stop it from starting. Quayside checked required variables and env files, bind-mounted folders and files, host ports and the ports images listen on, start order behind health checks, image platforms, secrets and configs, networks and volumes, settings that point at localhost or at services they can't reach, and Traefik labels.",
    { name },
  );

export const preflightKey = (engine: string, file: string | null | undefined) => [engine, "preflight", file] as const;

/** An app's preflight: what will stop it from starting, or make it misbehave, before it runs. */
export function usePreflight(file: string | null | undefined) {
  const engine = useActiveKind();
  return useQuery<Preflight>({ queryKey: preflightKey(engine, file), queryFn: () => api.appPreflight(engine, file!), enabled: !!file, staleTime: 30_000, retry: false });
}

export function problemsIn(findings: NetFinding[] | undefined) {
  return (findings ?? []).filter((f) => f.severity === "problem");
}

function Counts({ findings }: { findings: NetFinding[] }) {
  const t = useT();
  const c = countFindings(findings);
  const parts = [
    c.problem && t("appChecks.counts.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: c.problem }),
    c.warning && t("appChecks.counts.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: c.warning }),
    c.note && t("appChecks.counts.notes", { one: "{{count}} note", other: "{{count}} notes" }, { count: c.note }),
  ].filter(Boolean);
  return <>{parts.join(" · ")}</>;
}

/** The app's Checks tab. */
export function ChecksPanel({ name, file }: { name: string; file: string | null }) {
  const t = useT();
  const query = usePreflight(file);
  if (!file) {
    return (
      <EmptyState title={t("appChecks.noFile.title", "Nothing to check yet")}>
        {t("appChecks.noFile.body", "Quayside checks an app from its compose file. Open the file to see what might stop {{name}} from starting.", { name })}
      </EmptyState>
    );
  }
  if (query.error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("appChecks.error.title", "Couldn't check {{name}}", { name })}
        actions={
          <Button size="sm" onPress={() => void query.refetch()}>
            {t("appChecks.error.retry", "Try Again")}
          </Button>
        }
      >
        {query.error.message}
      </Banner>
    );
  }
  if (!query.data) return <SkeletonRows rows={3} label={t("appChecks.checking", "Checking {{name}}", { name })} />;
  const findings = query.data.findings;
  return (
    <div className="summary">
      <Section
        id="app-checks"
        title={t("appChecks.title", "Checks")}
        count={findings.length || undefined}
        actions={
          <Button size="sm" variant="quiet" icon={RotateCw} isPending={query.isRefetching} onPress={() => void query.refetch()}>
            {t("appChecks.again", "Check Again")}
          </Button>
        }
      >
        <div className="net-stack">
          {findings.length === 0 ? (
            <p className="summary-empty" role="status">
              <CircleCheck size={14} aria-hidden="true" className="net-ok-icon" /> {nothingFound(name)}
            </p>
          ) : (
            <>
              <p className="summary-empty" role="status">
                <T
                  id="appChecks.found"
                  message="{{counts}}. Problems stop the app from starting as written; warnings and notes don't. Quayside runs these checks again each time you start the app."
                  values={{ counts: <Counts findings={findings} /> }}
                />
              </p>
              <FindingsList findings={findings} extra={(f) => f.severity !== "note" && <SuggestFix file={file} finding={f} />} />
            </>
          )}
        </div>
      </Section>
    </div>
  );
}

/** Fix with AI on a finding: the assistant changes the compose file once the diff is approved, then checks again. */
function SuggestFix({ file, finding }: { file: string; finding: NetFinding }) {
  const t = useT();
  const engine = useActiveKind();
  const fix = useAssist({ label: t("appChecks.fix", "Fix with AI"), subject: finding.title, input: () => ({ assist: "fix", engine, file, finding }) });
  if (!fix.button) return null;
  return (
    <>
      <div className="finding-assist">{fix.button}</div>
      {fix.panel}
    </>
  );
}

/** The body of the confirmation Start shows when preflight found problems. */
export function PreflightProblems({ name, findings }: { name: string; findings: NetFinding[] }) {
  const t = useT();
  const problems = problemsIn(findings);
  const others = findings.length - problems.length;
  return (
    <div className="preflight-confirm">
      <p>
        {t(
          "appChecks.preflight.body",
          {
            "=0": "These will likely stop {{name}} from starting. Fix them and start again, or start anyway to see what happens.",
            one: "These will likely stop {{name}} from starting. Fix them and start again, or start anyway to see what happens. The app's Checks tab also lists {{count}} warning or note.",
            other: "These will likely stop {{name}} from starting. Fix them and start again, or start anyway to see what happens. The app's Checks tab also lists {{count}} warnings and notes.",
          },
          { name, count: others },
        )}
      </p>
      <div className="preflight-confirm-list">
        <FindingsList findings={problems} />
      </div>
    </div>
  );
}
