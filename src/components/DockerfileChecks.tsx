import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { BookOpen, CircleAlert, CircleX, Info, Layers, Lightbulb, MoveRight, PackageMinus, TriangleExclamationPoint, Wand } from "lucide-react";
import { Fragment, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Popover } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { baseFixId, craftApi, findingCounts, rememberDockerfile, tokenize, type BaseCandidate, type DockerfileCheck, type DockerfileFinding, type FindingCategory, type FindingSeverity, type FixPreview } from "../lib/craft";
import { INSTRUCTIONS, LEARN } from "../lib/dockerfileDocs";
import { formatBytes, pluralize } from "../lib/format";
import { DiffView } from "./ai/DiffView";
import { CopyButton } from "./DetailLayout";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, FormDialog, SkeletonRows } from "./ui";

export const SEVERITY: Record<FindingSeverity, LampSpec> = {
  problem: { tone: "danger", label: "Problem", icon: CircleX },
  warning: { tone: "warn", label: "Warning", icon: TriangleExclamationPoint },
  note: { tone: "info", label: "Note", icon: Info },
};

const CATEGORY: Record<FindingCategory, string> = {
  correctness: "Correctness",
  security: "Security",
  cache: "Build cache",
  size: "Image size",
};
const CATEGORY_ORDER: FindingCategory[] = ["correctness", "security", "cache", "size"];
const RANK: Record<FindingSeverity, number> = { problem: 0, warning: 1, note: 2 };

/** Checks a Dockerfile, rechecking when the window comes back, and remembers it for the Builds page. */
export function useDockerfileCheck(path: string | null, context?: string | null) {
  const query = useQuery({
    queryKey: ["craft", "check", path, context ?? null],
    queryFn: () => craftApi.check(path!, context),
    enabled: !!path,
    retry: false,
    staleTime: 0,
    refetchOnWindowFocus: true,
  });
  useEffect(() => {
    if (query.data) rememberDockerfile(query.data);
  }, [query.data]);
  return query;
}

/** What an instruction does, opened from its keyword in the code. */
function KeywordHelp({ keyword, written }: { keyword: string; written: string }) {
  const doc = INSTRUCTIONS[keyword];
  if (!doc) return <span className="df-tok" data-kind="keyword">{written}</span>;
  return (
    <DialogTrigger>
      <AriaButton className="df-keyword" aria-label={`What ${keyword} does`}>
        {written}
      </AriaButton>
      <Popover className="popover df-help-popover" placement="bottom start" offset={4}>
        <Dialog className="df-help" aria-label={`What ${keyword} does`}>
          <Heading slot="title" className="df-help-title mono">
            {keyword}
          </Heading>
          <p>{doc.summary}</p>
          {doc.forms.length > 0 && (
            <ul className="df-help-forms mono" translate="no">
              {doc.forms.map((f) => (
                <li key={f}>{f}</li>
              ))}
            </ul>
          )}
          {doc.gotchas.length > 0 && (
            <ul className="df-help-gotchas">
              {doc.gotchas.map((g) => (
                <li key={g}>{g}</li>
              ))}
            </ul>
          )}
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}

/**
 * The Dockerfile with each finding marked beside its first line. Markers select a finding;
 * instruction keywords open what that instruction does.
 */
export function DockerfileCode({
  check,
  selected,
  onSelect,
  failedLine,
}: {
  check: Pick<DockerfileCheck, "text" | "findings" | "instructions">;
  selected: string | null;
  onSelect: (id: string) => void;
  failedLine?: number | null;
}) {
  const lines = useMemo(() => check.text.replace(/\r/g, "").replace(/\n$/, "").split("\n"), [check.text]);
  const starts = useMemo(() => new Map(check.instructions.map((i) => [i.line, i.keyword])), [check.instructions]);
  const byLine = useMemo(() => {
    const map = new Map<number, DockerfileFinding[]>();
    for (const f of check.findings) map.set(f.line, [...(map.get(f.line) ?? []), f]);
    for (const list of map.values()) list.sort((a, b) => RANK[a.severity] - RANK[b.severity]);
    return map;
  }, [check.findings]);
  const chosen = check.findings.find((f) => f.id === selected);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!chosen) return;
    ref.current?.querySelector<HTMLElement>(`[data-line="${chosen.line}"]`)?.scrollIntoView({ block: "nearest" });
  }, [chosen]);
  return (
    <div className="df-code mono" ref={ref} role="group" aria-label="Dockerfile" translate="no" style={{ "--gutter": `${String(lines.length).length + 1}ch` } as React.CSSProperties}>
      {lines.map((text, i) => {
        const n = i + 1;
        const here = byLine.get(n);
        const inChosen = chosen && n >= chosen.line && n <= chosen.endLine;
        const keyword = starts.get(n);
        return (
          <div key={n} className="df-line" data-line={n} data-selected={inChosen || undefined} data-failed={failedLine === n || undefined}>
            <span className="df-mark">
              {here && (
                <AriaButton
                  className="df-marker"
                  data-tone={SEVERITY[here[0].severity].tone}
                  aria-label={`Line ${n}: ${here.map((f) => `${SEVERITY[f.severity].label}, ${f.title}`).join("; ")}`}
                  onPress={() => onSelect(here.find((f) => f.id !== selected)?.id ?? here[0].id)}
                >
                  {(() => {
                    const Icon = SEVERITY[here[0].severity].icon;
                    return <Icon size={12} strokeWidth={2.5} aria-hidden="true" />;
                  })()}
                </AriaButton>
              )}
            </span>
            <span className="df-no" aria-hidden="true">
              {n}
            </span>
            <code className="df-text">
              {tokenize(text, !!keyword).map((t, j) =>
                t.kind === "keyword" && keyword ? (
                  <KeywordHelp key={j} keyword={keyword} written={t.text} />
                ) : (
                  <span key={j} className="df-tok" data-kind={t.kind}>
                    {t.text}
                  </span>
                ),
              )}
              {text === "" && " "}
            </code>
          </div>
        );
      })}
    </div>
  );
}

/** The stages of a multi-stage build, each with its base and the stages it copies from. */
export function StagesStrip({ check }: { check: Pick<DockerfileCheck, "stages"> }) {
  if (check.stages.length < 2) return null;
  const label = (i: number) => check.stages[i].name ?? `stage ${i}`;
  return (
    <ol className="df-stages" aria-label="Build stages">
      {check.stages.map((s) => (
        <li key={s.index} className="df-stage" data-final={s.isFinal || undefined}>
          <span className="df-stage-head">
            <Layers size={14} aria-hidden="true" />
            <span className="df-stage-name mono" translate="no">
              {s.name ?? (s.isFinal && check.stages.length > 1 ? "final" : `stage ${s.index}`)}
            </span>
            {s.isFinal && <span className="tag">Final image</span>}
          </span>
          <span className="df-stage-base mono truncate" translate="no" title={s.base}>
            from {s.fromStage != null ? label(s.fromStage) : s.base || "?"}
          </span>
          {s.copiesFrom.length > 0 && (
            <span className="df-stage-copies subtle">
              <MoveRight size={12} aria-hidden="true" /> copies from {s.copiesFrom.map(label).join(", ")}
            </span>
          )}
        </li>
      ))}
    </ol>
  );
}

function FindingCard({ finding, selected, onSelect, onFix }: { finding: DockerfileFinding; selected: boolean; onSelect: () => void; onFix?: () => void }) {
  const ref = useRef<HTMLLIElement>(null);
  useEffect(() => {
    if (selected) ref.current?.scrollIntoView({ block: "nearest" });
  }, [selected]);
  const lines = finding.endLine > finding.line ? `Lines ${finding.line} to ${finding.endLine}` : `Line ${finding.line}`;
  return (
    <li ref={ref} className="df-finding" data-selected={selected || undefined} data-severity={finding.severity}>
      <AriaButton className="df-finding-head" onPress={onSelect} aria-current={selected || undefined}>
        <Lamp spec={SEVERITY[finding.severity]} hideLabel />
        <span className="df-finding-title">{finding.title}</span>
        <span className="df-finding-line num subtle">{lines}</span>
      </AriaButton>
      <div className="df-finding-body">
        <p>{finding.detail}</p>
        <p>
          <strong>Fix: </strong>
          {finding.fix}
        </p>
        {finding.snippet && (
          <div className="df-snippet">
            <pre className="mono" translate="no">
              {finding.snippet}
            </pre>
            <CopyButton value={finding.snippet} label="Copy the snippet" />
          </div>
        )}
        <div className="df-finding-foot">
          <span className="subtle mono" translate="no">
            {finding.rule}
            {finding.dockerCheck ? ` · Docker check ${finding.dockerCheck}` : ""}
          </span>
          {onFix && finding.fixable && (
            <Button size="sm" icon={Wand} onPress={onFix}>
              Fix This
            </Button>
          )}
        </div>
      </div>
    </li>
  );
}

/** Findings grouped by category, worst first, with a fix for those Quayside can make. */
export function FindingsList({
  check,
  selected,
  onSelect,
  onFix,
  empty,
}: {
  check: Pick<DockerfileCheck, "findings">;
  selected: string | null;
  onSelect: (id: string) => void;
  onFix?: (ids: string[]) => void;
  /** What to say when there's nothing to fix; the workbench points at its Learn tab. */
  empty?: string;
}) {
  const counts = findingCounts(check.findings);
  const fixable = check.findings.filter((f) => f.fixable);
  if (check.findings.length === 0) {
    return (
      <Banner tone="ok" icon={Lightbulb} title="Nothing to fix">
        {empty ?? "Quayside's checks found nothing in this Dockerfile. The Learn tab explains what each instruction does."}
      </Banner>
    );
  }
  return (
    <div className="df-findings">
      <div className="df-findings-bar">
        <span className="df-counts" role="status">
          {[counts.problems && pluralize(counts.problems, "problem"), counts.warnings && pluralize(counts.warnings, "warning"), counts.notes && pluralize(counts.notes, "note")].filter(Boolean).join(" · ")}
        </span>
        {onFix && fixable.length > 0 && (
          <Button size="sm" variant="primary" icon={Wand} onPress={() => onFix(fixable.map((f) => f.id))}>
            Review {pluralize(fixable.length, "Fix", "Fixes")}…
          </Button>
        )}
      </div>
      {CATEGORY_ORDER.map((c) => {
        const list = check.findings.filter((f) => f.category === c).sort((a, b) => RANK[a.severity] - RANK[b.severity] || a.line - b.line);
        if (list.length === 0) return null;
        return (
          <section key={c} className="df-category" aria-label={CATEGORY[c]}>
            <h3 className="df-category-title">
              {CATEGORY[c]} <span className="subtle num">{list.length}</span>
            </h3>
            <ul className="df-finding-list">
              {list.map((f) => (
                <FindingCard key={f.id} finding={f} selected={selected === f.id} onSelect={() => onSelect(f.id)} onFix={onFix ? () => onFix([f.id]) : undefined} />
              ))}
            </ul>
          </section>
        );
      })}
    </div>
  );
}

/**
 * Shows what the chosen fixes change, as diffs, and writes them only when asked. The write is
 * refused if the file changed since it was checked.
 */
export function FixReviewDialog({ check, fixes, onClose, onApplied }: { check: DockerfileCheck; fixes: string[] | null; onClose: () => void; onApplied: (next: DockerfileCheck) => void }) {
  const { notify } = useActivity();
  const preview = useQuery({
    queryKey: ["craft", "preview", check.path, check.fingerprint, fixes],
    queryFn: () => craftApi.fixPreview(check.path, check.context, check.fingerprint, fixes!),
    enabled: !!fixes?.length,
    retry: false,
    gcTime: 0,
  });
  const apply = useMutation({
    mutationFn: () => craftApi.fixApply(check.path, check.context, check.fingerprint, fixes!),
    onSuccess: (next) => {
      const fixed = preview.data?.applied.length ?? 0;
      notify({ tone: "ok", title: fixed === 1 ? "Made 1 fix" : `Made ${fixed} fixes`, description: next.findings.length ? `${pluralize(next.findings.length, "finding")} left.` : "Nothing left to fix." }, "info");
      onApplied(next);
    },
    onError: (e: { message: string }) => notify({ tone: "danger", title: "Couldn't make the fixes", description: e.message }, "failure"),
  });
  const data: FixPreview | undefined = preview.data;
  return (
    <FormDialog
      isOpen={!!fixes}
      onOpenChange={(open) => !open && onClose()}
      title={fixes && fixes.length > 1 ? `Make ${fixes.length} fixes?` : "Make this fix?"}
      submitLabel={data && data.files.some((f) => f.created) ? "Make Fixes and Create File" : "Make Fixes"}
      isPending={apply.isPending}
      hideSubmit={!data || data.files.length === 0}
      onSubmit={async () => {
        try {
          await apply.mutateAsync();
          return true;
        } catch {
          return false;
        }
      }}
    >
      {preview.isPending ? (
        <SkeletonRows rows={5} label="Working out the changes" />
      ) : preview.error ? (
        <Banner tone="danger" icon={CircleAlert} title="Couldn't work out the changes">
          {preview.error.message}
        </Banner>
      ) : data ? (
        <>
          {data.files.length === 0 ? <p>None of these fixes change the file as it is now.</p> : <p>Quayside writes these changes. Nothing else in the files changes.</p>}
          {data.files.map((f) => (
            <Fragment key={f.path}>
              {f.created && <p className="subtle">Creates {f.path}.</p>}
              <DiffView file={f.path} diff={f.diff} />
            </Fragment>
          ))}
          {data.skipped.length > 0 && (
            <Banner tone="info" icon={Info} title={`${pluralize(data.skipped.length, "fix", "fixes")} left out`} quiet>
              <ul className="reset-list">
                {data.skipped.map((s) => (
                  <li key={s}>{s}</li>
                ))}
              </ul>
            </Banner>
          )}
        </>
      ) : null}
    </FormDialog>
  );
}

function sizeDelta(candidate: BaseCandidate, current: number | null) {
  if (candidate.size == null) return null;
  if (current == null || current === 0) return formatBytes(candidate.size);
  const saved = current - candidate.size;
  const pct = Math.round((saved / current) * 100);
  return saved > 0 ? `${formatBytes(candidate.size)}, ${pct}% smaller` : `${formatBytes(candidate.size)}, not smaller`;
}

/** Smaller images of the same version as `image`, from its registry, with what each costs. */
export function BaseAdvicePanel({ image, line, onUse }: { image: string; line?: number; onUse?: (fixId: string) => void }) {
  const advice = useQuery({ queryKey: ["craft", "base", image], queryFn: () => craftApi.baseAdvice(image), staleTime: 10 * 60_000, retry: false });
  if (advice.isPending) return <SkeletonRows rows={3} label={`Looking for smaller images than ${image}`} />;
  if (advice.error) return <Banner tone="warn" icon={CircleAlert} title={`Couldn't look up ${image}`}>{advice.error.message}</Banner>;
  const a = advice.data;
  return (
    <section className="df-base" aria-label={`Smaller images than ${image}`}>
      <p className="df-base-current">
        <span className="mono" translate="no">
          {a.image}
        </span>
        {a.size != null && (
          <span className="subtle">
            {" "}
            · {formatBytes(a.size)} to download{a.platform ? ` for ${a.platform}` : ""}
          </span>
        )}
      </p>
      {a.note && <p className="subtle">{a.note}</p>}
      {a.candidates.length === 0 ? (
        <p className="subtle">Quayside doesn't know a smaller image of the same version for this one.</p>
      ) : (
        <ul className="df-base-list">
          {a.candidates.map((c) => {
            const smaller = c.size != null && a.size != null && c.size < a.size;
            return (
              <li key={c.reference} className="df-base-item">
                <div className="df-base-row">
                  <PackageMinus size={14} aria-hidden="true" />
                  <span className="mono truncate" translate="no" title={c.reference}>
                    {c.reference}
                  </span>
                  <span className="num subtle df-base-size">{sizeDelta(c, a.size)}</span>
                  {onUse && line != null && c.swap && smaller && (
                    <Button size="sm" onPress={() => onUse(baseFixId(line, c.reference))}>
                      Use This Image
                    </Button>
                  )}
                </div>
                <ul className="df-base-tradeoffs">
                  {c.tradeoffs.map((t) => (
                    <li key={t}>{t}</li>
                  ))}
                </ul>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

/** Short explanations of the parts of a Dockerfile people most often get wrong. */
export function LearnPanel() {
  return (
    <div className="df-learn">
      {LEARN.map((t) => (
        <details key={t.id} className="df-learn-topic">
          <summary>
            <BookOpen size={14} aria-hidden="true" />
            {t.title}
          </summary>
          {t.body.map((p) => (
            <p key={p}>{p}</p>
          ))}
          {t.example && (
            <pre className="df-learn-example mono" translate="no">
              {t.example}
            </pre>
          )}
          {t.id === "cmd-entrypoint" && <CmdEntrypointTable />}
        </details>
      ))}
    </div>
  );
}

/** Docker's table of what runs for each combination of ENTRYPOINT and CMD. */
function CmdEntrypointTable() {
  const rows: [string, ReactNode, ReactNode, ReactNode][] = [
    ["No CMD", <span className="subtle">Nothing to run</span>, "/bin/sh -c e", "e"],
    ['CMD ["c", "a1"]', "c a1", "/bin/sh -c e", "e c a1"],
    ["CMD c a1", "/bin/sh -c c a1", "/bin/sh -c e", "e /bin/sh -c c a1"],
  ];
  return (
    <table className="df-matrix">
      <caption className="visually-hidden">What runs for each combination of CMD and ENTRYPOINT</caption>
      <thead>
        <tr>
          <th scope="col">CMD</th>
          <th scope="col">No ENTRYPOINT</th>
          <th scope="col">ENTRYPOINT e (shell form)</th>
          <th scope="col">ENTRYPOINT ["e"]</th>
        </tr>
      </thead>
      <tbody>
        {rows.map(([cmd, ...cells]) => (
          <tr key={cmd}>
            <th scope="row" className="mono">
              {cmd}
            </th>
            {cells.map((c, i) => (
              <td key={i} className="mono">
                {c}
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/** Applies a fix chosen outside the findings list, such as a base image, through the same review. */
export function useFixReview(check: DockerfileCheck | undefined) {
  const queryClient = useQueryClient();
  const [fixes, setFixes] = useState<string[] | null>(null);
  const dialog = check ? (
    <FixReviewDialog
      check={check}
      fixes={fixes}
      onClose={() => setFixes(null)}
      onApplied={(next) => {
        queryClient.setQueriesData<DockerfileCheck>({ queryKey: ["craft", "check", check.path] }, (old) => (old ? next : old));
        setFixes(null);
      }}
    />
  ) : null;
  return { review: setFixes, dialog };
}
