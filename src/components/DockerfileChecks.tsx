import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { BookOpen, CircleAlert, CircleX, Info, Layers, Lightbulb, MoveRight, PackageMinus, TriangleExclamationPoint, Wand } from "lucide-react";
import { Fragment, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Popover, ToggleButton } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { baseFixId, craftApi, findingCounts, rememberDockerfile, tokenize, type BaseCandidate, type DockerfileCheck, type DockerfileFinding, type FindingCategory, type FindingSeverity, type FixPreview } from "../lib/craft";
import { INSTRUCTIONS, LEARN } from "../lib/dockerfileDocs";
import { editorApi, type TextFix } from "../lib/dockerfileEditorCalls";
import { formatBytes } from "../lib/format";
import { useT, type Translate } from "../lib/i18n";
import { formatList } from "../lib/lists";
import { DiffView } from "./ai/DiffView";
import { CopyButton } from "./DetailLayout";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, SkeletonRows } from "./ui";
import { FormDialog } from "./pageControls";

export const severityLamps = (t: Translate): Record<FindingSeverity, LampSpec> => ({
  problem: { tone: "danger", label: t("dockerfileChecks.severity.problem", "Problem"), icon: CircleX },
  warning: { tone: "warn", label: t("dockerfileChecks.severity.warning", "Warning"), icon: TriangleExclamationPoint },
  note: { tone: "info", label: t("dockerfileChecks.severity.note", "Note"), icon: Info },
});

export const categoryNames = (t: Translate): Record<FindingCategory, string> => ({
  correctness: t("dockerfileChecks.category.correctness", "Correctness"),
  security: t("dockerfileChecks.category.security", "Security"),
  cache: t("dockerfileChecks.category.cache", "Build cache"),
  size: t("dockerfileChecks.category.size", "Image size"),
});
const CATEGORY_ORDER: FindingCategory[] = ["correctness", "security", "cache", "size"];
export const RANK: Record<FindingSeverity, number> = { problem: 0, warning: 1, note: 2 };

/**
 * Checks a Dockerfile, rechecking when the window comes back unless the caller watches for that
 * itself, and remembers it for the Builds page.
 */
export function useDockerfileCheck(path: string | null, context?: string | null, { refetchOnWindowFocus = true }: { refetchOnWindowFocus?: boolean } = {}) {
  const query = useQuery({
    queryKey: ["craft", "check", path, context ?? null],
    queryFn: () => craftApi.check(path!, context),
    enabled: !!path,
    retry: false,
    staleTime: 0,
    refetchOnWindowFocus,
  });
  useEffect(() => {
    if (query.data) rememberDockerfile(query.data);
  }, [query.data]);
  return query;
}

/** What an instruction does, opened from its keyword in the code. */
function KeywordHelp({ keyword, written }: { keyword: string; written: string }) {
  const t = useT();
  const doc = INSTRUCTIONS[keyword];
  if (!doc) return <span className="df-tok" data-kind="keyword">{written}</span>;
  return (
    <DialogTrigger>
      <AriaButton className="df-keyword" aria-label={t("dockerfileChecks.keyword.label", "What {{keyword}} does", { keyword })}>
        {written}
      </AriaButton>
      <Popover className="popover df-help-popover" placement="bottom start" offset={4}>
        <Dialog className="df-help" aria-label={t("dockerfileChecks.keyword.label", "What {{keyword}} does", { keyword })}>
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
  const t = useT();
  const lamps = severityLamps(t);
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
    // i18n-ignore: a file name, the same in every language.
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
                  data-tone={lamps[here[0].severity].tone}
                  aria-label={t("dockerfileChecks.code.marker", "Line {{line}}: {{findings}}", { line: String(n), findings: here.map((f) => `${lamps[f.severity].label}, ${f.title}`).join("; ") })}
                  onPress={() => onSelect(here.find((f) => f.id !== selected)?.id ?? here[0].id)}
                >
                  {(() => {
                    const Icon = lamps[here[0].severity].icon;
                    return <Icon size={12} strokeWidth={2.5} aria-hidden="true" />;
                  })()}
                </AriaButton>
              )}
            </span>
            <span className="df-no" aria-hidden="true">
              {n}
            </span>
            <code className="df-text">
              {tokenize(text, !!keyword).map((token, j) =>
                token.kind === "keyword" && keyword ? (
                  <KeywordHelp key={j} keyword={keyword} written={token.text} />
                ) : (
                  <span key={j} className="df-tok" data-kind={token.kind}>
                    {token.text}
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

/**
 * The stages of a multi-stage build, each with its base and the stages it copies from. With
 * `onSelect`, each stage is a toggle button: the editor folds the other stages while one is pressed.
 * `always` shows a lone stage too, so a strip that has appeared stays put while the file changes.
 */
export function StagesStrip({ check, selected, onSelect, always = false }: { check: Pick<DockerfileCheck, "stages">; selected?: number | null; onSelect?: (index: number | null) => void; always?: boolean }) {
  const t = useT();
  const hint = useId();
  if (check.stages.length < (always ? 1 : 2)) return null;
  // An unnamed stage goes by its index, as `COPY --from=0` names it.
  const label = (i: number) => check.stages[i].name ?? t("dockerfileChecks.stages.index", "Stage {{index}}", { index: String(i) });
  return (
    <>
      {onSelect && (
        <span id={hint} hidden>
          {t("dockerfileChecks.stages.foldOthers", "Pressed, the editor folds the other stages.")}
        </span>
      )}
      <ol className="df-stages" aria-label={t("dockerfileChecks.stages.label", "Build stages")}>
      {check.stages.map((s) => {
        const body = (
          <>
            <span className="df-stage-head">
              <Layers size={14} aria-hidden="true" />
              <span className={s.name ? "df-stage-name mono" : "df-stage-name"} translate={s.name ? "no" : undefined}>
                {s.name ?? (s.isFinal && check.stages.length > 1 ? t("dockerfileChecks.stages.finalImage", "Final image") : label(s.index))}
              </span>
              {s.isFinal && s.name && <span className="tag">{t("dockerfileChecks.stages.finalImage", "Final image")}</span>}
            </span>
            <span className="df-stage-base mono truncate" translate="no" title={s.base}>
              {t("dockerfileChecks.stages.from", "from {{base}}", { base: s.fromStage != null ? label(s.fromStage) : s.base || "?" })}
            </span>
            {s.copiesFrom.length > 0 && (
              <span className="df-stage-copies subtle">
                <MoveRight size={12} aria-hidden="true" /> {t("dockerfileChecks.stages.copiesFrom", "copies from {{stages}}", { stages: formatList(s.copiesFrom.map(label)) })}
              </span>
            )}
          </>
        );
        return (
          <li key={s.index} className="df-stage" data-final={s.isFinal || undefined} data-selected={(onSelect && selected === s.index) || undefined}>
            {onSelect ? (
              <ToggleButton
                className="df-stage-toggle"
                isSelected={selected === s.index}
                onChange={(on) => onSelect(on ? s.index : null)}
                aria-describedby={hint}
              >
                {body}
              </ToggleButton>
            ) : (
              body
            )}
          </li>
        );
      })}
      </ol>
    </>
  );
}

function FindingCard({ finding, selected, onSelect, onFix }: { finding: DockerfileFinding; selected: boolean; onSelect: () => void; onFix?: () => void }) {
  const t = useT();
  const ref = useRef<HTMLLIElement>(null);
  useEffect(() => {
    if (selected) ref.current?.scrollIntoView({ block: "nearest" });
  }, [selected]);
  const lines = finding.endLine > finding.line ? t("dockerfileChecks.finding.lines", "Lines {{from}} to {{to}}", { from: String(finding.line), to: String(finding.endLine) }) : t("dockerfileChecks.finding.line", "Line {{line}}", { line: String(finding.line) });
  return (
    <li ref={ref} className="df-finding" data-selected={selected || undefined} data-severity={finding.severity}>
      <AriaButton className="df-finding-head" onPress={onSelect} aria-current={selected || undefined}>
        <Lamp spec={severityLamps(t)[finding.severity]} hideLabel />
        <span className="df-finding-title">{finding.title}</span>
        <span className="df-finding-line num subtle">{lines}</span>
      </AriaButton>
      <div className="df-finding-body">
        <p>{finding.detail}</p>
        <p>
          <strong>{`${t("dockerfileChecks.finding.fixLabel", "Fix:")} `}</strong>
          {finding.fix}
        </p>
        {finding.snippet && (
          <div className="df-snippet">
            <pre className="mono" translate="no">
              {finding.snippet}
            </pre>
            <CopyButton value={finding.snippet} label={t("dockerfileChecks.finding.copySnippet", "Copy the snippet")} copied={t("dockerfileChecks.finding.copiedSnippet", "Copied the snippet")} />
          </div>
        )}
        <div className="df-finding-foot">
          <span className="subtle mono" translate="no">
            {finding.rule}
            {finding.dockerCheck ? ` · ${t("dockerfileChecks.finding.dockerCheck", "Docker check {{name}}", { name: finding.dockerCheck })}` : ""}
          </span>
          {onFix && finding.fixable && (
            <Button size="sm" icon={Wand} onPress={onFix}>
              {t("dockerfileChecks.finding.fixThis", "Fix This")}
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
  announce = true,
}: {
  check: Pick<DockerfileCheck, "findings">;
  selected: string | null;
  onSelect: (id: string) => void;
  onFix?: (ids: string[]) => void;
  /** What to say when there's nothing to fix; the workbench points at its Learn tab. */
  empty?: string;
  /** Whether the counts are a live region. The editor says them itself, once per check. */
  announce?: boolean;
}) {
  const t = useT();
  const counts = findingCounts(check.findings);
  const fixable = check.findings.filter((f) => f.fixable);
  if (check.findings.length === 0) {
    return (
      <Banner tone="ok" icon={Lightbulb} title={t("dockerfileChecks.findings.none.title", "Nothing to fix")}>
        {empty ?? t("dockerfileChecks.findings.none.body", "Quayside's checks found nothing in this Dockerfile. The Learn tab explains what each instruction does.")}
      </Banner>
    );
  }
  const categories = categoryNames(t);
  return (
    <div className="df-findings">
      <div className="df-findings-bar">
        <span className="df-counts" role={announce ? "status" : undefined}>
          {[counts.problems && t("dockerfileChecks.findings.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: counts.problems }), counts.warnings && t("dockerfileChecks.findings.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: counts.warnings }), counts.notes && t("dockerfileChecks.findings.notes", { one: "{{count}} note", other: "{{count}} notes" }, { count: counts.notes })].filter(Boolean).join(" · ")}
        </span>
        {onFix && fixable.length > 0 && (
          <Button size="sm" variant="primary" icon={Wand} onPress={() => onFix(fixable.map((f) => f.id))}>
            {t("dockerfileChecks.findings.review", { one: "Review {{count}} Fix…", other: "Review {{count}} Fixes…" }, { count: fixable.length })}
          </Button>
        )}
      </div>
      {CATEGORY_ORDER.map((c) => {
        const list = check.findings.filter((f) => f.category === c).sort((a, b) => RANK[a.severity] - RANK[b.severity] || a.line - b.line);
        if (list.length === 0) return null;
        return (
          <section key={c} className="df-category" aria-label={categories[c]}>
            <h3 className="df-category-title">
              {categories[c]} <span className="subtle num">{list.length}</span>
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

/** Where reviewed fixes go: the Dockerfile editor, rather than the file. */
export interface FixTarget {
  /** The editor's text now. */
  text: () => string;
  /** Puts the fixed text in the editor, as one change. */
  apply: (fixed: TextFix) => void;
}

let openings = 0;

/**
 * Shows what the chosen fixes change, as diffs, and makes them only when asked. On a file, the write
 * is refused if the file changed since it was checked. In the editor, the fixes change the editor's
 * text (Save writes it), and a .dockerignore change is written when the person confirms it.
 */
export function FixReviewDialog({
  check,
  fixes,
  editor,
  onClose,
  onApplied,
}: {
  check: DockerfileCheck;
  fixes: string[] | null;
  editor?: FixTarget;
  onClose: () => void;
  onApplied: (next: DockerfileCheck | null) => void;
}) {
  const t = useT();
  const { notify } = useActivity();
  // Each opening of the dialog previews the editor's text as it is then.
  const opened = useMemo(() => ++openings, [fixes]);
  const preview = useQuery<FixPreview>({
    queryKey: ["craft", "preview", check.path, editor ? opened : check.fingerprint, fixes],
    queryFn: () => (editor ? editorApi.fixText(editor.text(), check.path, check.context, fixes!, false) : craftApi.fixPreview(check.path, check.context, check.fingerprint, fixes!)),
    enabled: !!fixes?.length,
    retry: false,
    gcTime: 0,
  });
  const apply = useMutation({
    mutationFn: async () => {
      if (!editor) return craftApi.fixApply(check.path, check.context, check.fingerprint, fixes!);
      const fixed = await editorApi.fixText(editor.text(), check.path, check.context, fixes!, true);
      editor.apply(fixed);
      return null;
    },
    onSuccess: (next) => {
      const fixed = preview.data?.applied.length ?? 0;
      const made = t("dockerfileChecks.fixes.made", { one: "Made {{count}} fix", other: "Made {{count}} fixes" }, { count: fixed });
      if (next)
        notify({ tone: "ok", title: made, description: next.findings.length ? t("dockerfileChecks.fixes.left", { one: "{{count}} finding left.", other: "{{count}} findings left." }, { count: next.findings.length }) : t("dockerfileChecks.fixes.noneLeft", "Nothing left to fix.") }, "info");
      else notify({ tone: "ok", title: made, description: t("dockerfileChecks.fixes.inEditor", "They're in the editor. Save writes them to the Dockerfile.") }, "info");
      onApplied(next);
    },
    onError: (e: { message: string }) => notify({ tone: "danger", title: t("dockerfileChecks.fixes.failed", "Couldn't make the fixes"), description: e.message }, "failure"),
  });
  const data: FixPreview | undefined = preview.data;
  const ignore = data?.files.find((f) => f.path !== check.path);
  return (
    <FormDialog
      size="full"
      isOpen={!!fixes}
      onOpenChange={(open) => !open && onClose()}
      title={fixes && fixes.length > 1 ? t("dockerfileChecks.fixes.title.several", "Make {{count}} fixes?", { count: fixes.length }) : t("dockerfileChecks.fixes.title.single", "Make this fix?")}
      submitLabel={data && data.files.some((f) => f.created) ? t("dockerfileChecks.fixes.submitCreate", "Make Fixes and Create File") : t("dockerfileChecks.fixes.submit", "Make Fixes")}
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
        <SkeletonRows rows={5} label={t("dockerfileChecks.fixes.working", "Working out the changes")} />
      ) : preview.error ? (
        <Banner tone="danger" icon={CircleAlert} title={t("dockerfileChecks.fixes.workFailed", "Couldn't work out the changes")}>
          {preview.error.message}
        </Banner>
      ) : data ? (
        <>
          {data.files.length === 0 ? (
            <p>{t("dockerfileChecks.fixes.noChange", "None of these fixes change the file as it is now.")}</p>
          ) : !editor ? (
            <p>{t("dockerfileChecks.fixes.writes", "Quayside writes these changes. Nothing else in the files changes.")}</p>
          ) : ignore ? (
            <p>{t("dockerfileChecks.fixes.editorAndIgnore", "The Dockerfile's changes go into the editor, and Save writes them. Quayside writes the {{file}} change when you make the fixes.", { file: ignore.path.split(/[\\/]/).pop() ?? ignore.path })}</p>
          ) : (
            <p>{t("dockerfileChecks.fixes.editor", "These changes go into the editor, where Undo takes them back. Save writes them to the Dockerfile.")}</p>
          )}
          {data.files.map((f) => (
            <Fragment key={f.path}>
              {f.created && <p className="subtle">{t("dockerfileChecks.fixes.creates", "Creates {{path}}.", { path: f.path })}</p>}
              <DiffView file={f.path} diff={f.diff} />
            </Fragment>
          ))}
          {data.skipped.length > 0 && (
            <Banner tone="info" icon={Info} title={t("dockerfileChecks.fixes.skipped", { one: "{{count}} fix left out", other: "{{count}} fixes left out" }, { count: data.skipped.length })} quiet>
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

function sizeDelta(t: Translate, candidate: BaseCandidate, current: number | null) {
  if (candidate.size == null) return null;
  if (current == null || current === 0) return formatBytes(candidate.size);
  const saved = current - candidate.size;
  const pct = Math.round((saved / current) * 100);
  return saved > 0 ? t("dockerfileChecks.base.smaller", "{{size}}, {{percent}}% smaller", { size: formatBytes(candidate.size), percent: String(pct) }) : t("dockerfileChecks.base.notSmaller", "{{size}}, not smaller", { size: formatBytes(candidate.size) });
}

/** Smaller images of the same version as `image`, from its registry, with what each costs. */
export function BaseAdvicePanel({ image, line, onUse }: { image: string; line?: number; onUse?: (fixId: string) => void }) {
  const advice = useQuery({ queryKey: ["craft", "base", image], queryFn: () => craftApi.baseAdvice(image), staleTime: 10 * 60_000, retry: false });
  const t = useT();
  if (advice.isPending) return <SkeletonRows rows={3} label={t("dockerfileChecks.base.looking", "Looking for smaller images than {{image}}", { image })} />;
  if (advice.error) return <Banner tone="warn" icon={CircleAlert} title={t("dockerfileChecks.base.failed", "Couldn't look up {{image}}", { image })}>{advice.error.message}</Banner>;
  const a = advice.data;
  return (
    <section className="df-base" aria-label={t("dockerfileChecks.base.label", "Smaller images than {{image}}", { image })}>
      <p className="df-base-current">
        <span className="mono" translate="no">
          {a.image}
        </span>
        {a.size != null && (
          <span className="subtle">
            {" "}
            · {a.platform ? t("dockerfileChecks.base.downloadFor", "{{size}} to download for {{platform}}", { size: formatBytes(a.size), platform: a.platform }) : t("dockerfileChecks.base.download", "{{size}} to download", { size: formatBytes(a.size) })}
          </span>
        )}
      </p>
      {a.note && <p className="subtle">{a.note}</p>}
      {a.candidates.length === 0 ? (
        <p className="subtle">{t("dockerfileChecks.base.none", "Quayside doesn't know a smaller image of the same version for this one.")}</p>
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
                  <span className="num subtle df-base-size">{sizeDelta(t, c, a.size)}</span>
                  {onUse && line != null && c.swap && smaller && (
                    <Button size="sm" onPress={() => onUse(baseFixId(line, c.reference))}>
                      {t("dockerfileChecks.base.use", "Use This Image")}
                    </Button>
                  )}
                </div>
                <ul className="df-base-tradeoffs">
                  {c.tradeoffs.map((tradeoff) => (
                    <li key={tradeoff}>{tradeoff}</li>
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
  useT();
  return (
    <div className="df-learn">
      {LEARN.map((topic) => (
        <details key={topic.id} className="df-learn-topic">
          <summary>
            <BookOpen size={14} aria-hidden="true" />
            {topic.title}
          </summary>
          {topic.body.map((p) => (
            <p key={p}>{p}</p>
          ))}
          {topic.example && (
            <pre className="df-learn-example mono" translate="no">
              {topic.example}
            </pre>
          )}
          {topic.id === "cmd-entrypoint" && <CmdEntrypointTable />}
        </details>
      ))}
    </div>
  );
}

/** Docker's table of what runs for each combination of ENTRYPOINT and CMD. */
function CmdEntrypointTable() {
  const t = useT();
  const rows: [string, ReactNode, ReactNode, ReactNode][] = [
    [t("dockerfileChecks.matrix.noCmd", "No CMD"), <span className="subtle">{t("dockerfileChecks.matrix.nothing", "Nothing to run")}</span>, "/bin/sh -c e", "e"],
    ['CMD ["c", "a1"]', "c a1", "/bin/sh -c e", "e c a1"],
    ["CMD c a1", "/bin/sh -c c a1", "/bin/sh -c e", "e /bin/sh -c c a1"],
  ];
  return (
    <table className="df-matrix">
      <caption className="visually-hidden">{t("dockerfileChecks.matrix.caption", "What runs for each combination of CMD and ENTRYPOINT")}</caption>
      <thead>
        <tr>
          {/* i18n-ignore: a Dockerfile instruction, typed as it is. */}
          <th scope="col">CMD</th>
          <th scope="col">{t("dockerfileChecks.matrix.noEntrypoint", "No ENTRYPOINT")}</th>
          <th scope="col">{t("dockerfileChecks.matrix.shellForm", "ENTRYPOINT e (shell form)")}</th>
          {/* i18n-ignore: an instruction in exec form, typed as it is. */}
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

/**
 * Applies a fix chosen outside the findings list, such as a base image, through the same review.
 * With `editor`, the fixes go into the Dockerfile editor's text rather than the file.
 */
export function useFixReview(check: DockerfileCheck | undefined, editor?: FixTarget) {
  const queryClient = useQueryClient();
  const [fixes, setFixes] = useState<string[] | null>(null);
  const dialog = check ? (
    <FixReviewDialog
      check={check}
      fixes={fixes}
      editor={editor}
      onClose={() => setFixes(null)}
      onApplied={(next) => {
        if (next) queryClient.setQueriesData<DockerfileCheck>({ queryKey: ["craft", "check", check.path] }, (old) => (old ? next : old));
        setFixes(null);
      }}
    />
  ) : null;
  return { review: setFixes, dialog };
}
