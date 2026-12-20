import { useQuery } from "@tanstack/react-query";
import { CircleCheck, RotateCw, TriangleExclamationPoint } from "lucide-react";
import { api, type Preflight } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { pluralize } from "../lib/format";
import { countFindings, type NetFinding } from "../lib/netdiag";
import { FindingsList } from "./NetDiag";
import { Section } from "./Section";
import { Banner, Button, EmptyState, SkeletonRows } from "./ui";
import { useAssist } from "./ai/Assist";

/** What preflight looks at, in the words the empty state uses. */
const CHECKED =
  "required variables and env files, bind-mounted folders and files, host ports and the ports images listen on, start order behind health checks, image platforms, secrets and configs, networks and volumes, settings that point at localhost or at services they can't reach, and Traefik labels";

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
  const c = countFindings(findings);
  const parts = [c.problem && pluralize(c.problem, "problem"), c.warning && pluralize(c.warning, "warning"), c.note && pluralize(c.note, "note")].filter(Boolean);
  return <>{parts.join(" · ")}</>;
}

/** The app's Checks tab. */
export function ChecksPanel({ name, file }: { name: string; file: string | null }) {
  const query = usePreflight(file);
  if (!file) {
    return (
      <EmptyState title="Nothing to check yet">
        Quayside checks an app from its compose file. Open the file to see what might stop {name} from starting.
      </EmptyState>
    );
  }
  if (query.error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={`Couldn't check ${name}`}
        actions={
          <Button size="sm" onPress={() => void query.refetch()}>
            Try Again
          </Button>
        }
      >
        {query.error.message}
      </Banner>
    );
  }
  if (!query.data) return <SkeletonRows rows={3} label={`Checking ${name}`} />;
  const findings = query.data.findings;
  return (
    <div className="summary">
      <Section
        id="app-checks"
        title="Checks"
        count={findings.length || undefined}
        actions={
          <Button size="sm" variant="quiet" icon={RotateCw} isPending={query.isRefetching} onPress={() => void query.refetch()}>
            Check Again
          </Button>
        }
      >
        <div className="net-stack">
          {findings.length === 0 ? (
            <p className="summary-empty" role="status">
              <CircleCheck size={14} aria-hidden="true" className="net-ok-icon" /> Nothing in {name}'s compose file should stop it from starting. Quayside checked {CHECKED}.
            </p>
          ) : (
            <>
              <p className="summary-empty" role="status">
                <Counts findings={findings} />. Problems stop the app from starting as written; warnings and notes don't. Quayside runs these checks again each time you start the app.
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
  const engine = useActiveKind();
  const fix = useAssist({ label: "Fix with AI", subject: finding.title, input: () => ({ assist: "fix", engine, file, finding }) });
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
  const problems = problemsIn(findings);
  const others = findings.length - problems.length;
  return (
    <div className="preflight-confirm">
      <p>
        These will likely stop {name} from starting. Fix them and start again, or start anyway to see what happens.
        {others > 0 && ` The app's Checks tab also lists ${pluralize(others, "warning or note", "warnings and notes")}.`}
      </p>
      <div className="preflight-confirm-list">
        <FindingsList findings={problems} />
      </div>
    </div>
  );
}
