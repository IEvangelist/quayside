import { useQueryClient } from "@tanstack/react-query";
import { Bot, Cpu, Download, FolderLock, FolderOpen, Gauge, Globe, Hammer, Info, KeyRound, Plug } from "lucide-react";
import { useId, useState } from "react";
import { Input, Label, TextField } from "react-aria-components";
import { engineNames, type EngineErrorPayload, type Sandbox } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatRelative } from "../lib/format";
import { useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { platform } from "../lib/platform";
import { EGRESS_KEY, KEYS_KEY, PRESETS_KEY, egressSentence, sandboxApi, sandboxesKey, stepTitle, type EgressAnswer, type EgressRequest, type RunStep } from "../lib/sandboxes";
import { StepRow } from "./NetDiag";
import { Lamp } from "./status";
import { Button } from "./ui";

/** The icon for one sentence of what a sandbox can reach, by what it's about. */
function reachIcon(line: string) {
  // i18n-ignore-start: matches the English lines Rust sends in sandbox.reach
  if (line.startsWith("Runs ")) return Cpu;
  if (line.startsWith("No network") || line.startsWith("Reaches only")) return Globe;
  if (line.startsWith("Reads and changes")) return FolderOpen;
  if (line.startsWith("Reads ") || line.startsWith("No folders")) return FolderLock;
  if (line.startsWith("Gets ")) return KeyRound;
  if (line.startsWith("Before it first starts")) return Hammer;
  if (line.startsWith("The first time it starts")) return Download;
  if (line.startsWith("Programs on this computer")) return Plug;
  if (line.startsWith("It can ")) return Gauge;
  if (line.startsWith("One agent") || line.startsWith("No agent")) return Bot;
  // i18n-ignore-end
  return Info;
}

/** Everything a sandbox can reach and change, one sentence a line, as the review shows it. */
export function ReachList({ lines }: { lines: string[] }) {
  return (
    <ul className="sandbox-reach">
      {lines.map((line) => {
        const Icon = reachIcon(line);
        return (
          <li key={line}>
            <Icon size={16} aria-hidden="true" className="subtle" />
            <span>{line}</span>
          </li>
        );
      })}
    </ul>
  );
}

const clock = (ms: number | null) => (ms ? new Date(ms).toLocaleTimeString(formatLocale(), { hour: "numeric", minute: "2-digit" }) : "");

/** One host a sandbox tried and couldn't reach: what happened, then Deny, Allow Once and Always. */
function EgressCard({ request: r }: { request: EgressRequest }) {
  const t = useT();
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [pending, setPending] = useState<EgressAnswer | null>(null);
  const titleId = useId();
  const once = r.state === "allowedOnce";
  const target = r.port ? `${r.host}:${r.port}` : r.host;
  const answer = async (a: EgressAnswer) => {
    setPending(a);
    try {
      client.setQueryData(EGRESS_KEY, await sandboxApi.egressAnswer(engine, r.sandbox, r.host, a));
      if (a === "always") void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
      const title = a === "once" ? t("sandboxParts.egress.toast.once", "Allowed {{host}} once", { host: r.host }) : a === "always" ? t("sandboxParts.egress.toast.always", "{{sandbox}} can reach {{host}}", { sandbox: r.sandboxName, host: r.host }) : t("sandboxParts.egress.toast.deny", "Kept {{host}} out of {{sandbox}}", { host: r.host, sandbox: r.sandboxName });
      notify({ tone: a === "deny" ? "info" : "ok", title }, "info");
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxParts.egress.answerFailed", "Couldn't answer for {{host}}", { host: r.host }), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setPending(null);
    }
  };
  return (
    <article className="egress-card" data-state={r.state} aria-labelledby={titleId}>
      <span className="fact-icon" aria-hidden="true">
        <Globe size={16} />
      </span>
      <div className="egress-card-text">
        <p id={titleId} className="egress-card-title">
          {egressSentence(r)}
        </p>
        <p className="egress-card-detail">
          {once
            ? t("sandboxParts.egress.onceDetail", "Allowed once: its next request to {{host}} goes through, until {{time}}. Run it again in the sandbox.", { host: r.host, time: clock(r.untilMs) })
            : t("sandboxParts.egress.refusedDetail", { "=1": "{{method}} {{target}} was refused once, last {{when}}. It isn't one of the hosts the sandbox reaches.", other: "{{method}} {{target}} was refused {{count}} times, last {{when}}. It isn't one of the hosts the sandbox reaches." }, { count: r.count, method: r.method, target, when: formatRelative(r.lastMs / 1000) })}
        </p>
        {once && <Lamp spec={{ tone: "info", label: t("sandboxParts.egress.waiting", "Waiting for its next request"), icon: Info }} />}
      </div>
      <div className="egress-card-actions">
        <Button size="sm" isPending={pending === "deny"} isDisabled={!!pending} onPress={() => void answer("deny")}>
          {t("sandboxParts.egress.deny", "Deny")}
        </Button>
        {!once && (
          <Button size="sm" isPending={pending === "once"} isDisabled={!!pending} onPress={() => void answer("once")}>
            {t("sandboxParts.egress.allowOnce", "Allow Once")}
          </Button>
        )}
        <Button size="sm" variant="primary" isPending={pending === "always"} isDisabled={!!pending} onPress={() => void answer("always")}>
          {t("sandboxParts.egress.always", "Always for This Sandbox")}
        </Button>
      </div>
    </article>
  );
}

/** Hosts sandboxes asked for, newest first. Nothing when there are none. */
export function EgressCards({ requests }: { requests: EgressRequest[] }) {
  const t = useT();
  if (!requests.length) return null;
  const sorted = [...requests].sort((a, b) => b.lastMs - a.lastMs);
  return (
    <section className="egress-requests" aria-label={t("sandboxParts.egress.cards", "Hosts sandboxes asked to reach")}>
      {sorted.map((r) => (
        <EgressCard key={`${r.sandbox}:${r.host}`} request={r} />
      ))}
    </section>
  );
}

/** A start's stages as Trace a Request's step timeline: each lamp, title and its latest line. */
export function StartSteps({ steps, sandbox, agentName, running }: { steps: RunStep[]; sandbox: Pick<Sandbox, "name" | "image" | "preset" | "install" | "isolation">; agentName: string | null; running: boolean }) {
  const t = useT();
  const [open, setOpen] = useState<Record<string, boolean>>({});
  return (
    <ol className="steps trace-steps sandbox-steps" aria-label={t("sandboxParts.steps.label", "Starting {{name}}", { name: sandbox.name })} aria-busy={running || undefined}>
      {steps.map((s, i) => {
        const status = s.status;
        const summary = s.error ?? (status === "running" ? (s.lines.at(-1) ?? t("sandboxParts.steps.working", "Working…")) : status === "pass" ? t("sandboxParts.steps.done", "Done") : "");
        const evidence = s.lines.length > 1 ? [{ command: s.step === "install" ? (sandbox.install ?? "") : stepTitle(s.step, sandbox, agentName, t), output: s.lines.join("\n") }] : [];
        const elapsedMs = s.endedMs ? s.endedMs - s.startedMs : null;
        return (
          <StepRow
            key={s.step}
            index={i + 1}
            step={{ status, title: stepTitle(s.step, sandbox, agentName, t), summary, explanation: null, evidence, elapsedMs }}
            open={open[s.step] ?? (status === "fail" && evidence.length > 0)}
            onToggle={() => setOpen((o) => ({ ...o, [s.step]: !(o[s.step] ?? (status === "fail" && evidence.length > 0)) }))}
          />
        );
      })}
    </ol>
  );
}

/** A key an agent reads: saved or not, with a field to save or replace it. The value never comes back. */
export function KeyRow({ name, saved, usedBy }: { name: string; saved: boolean; usedBy?: string[] }) {
  const t = useT();
  const client = useQueryClient();
  const engine = useActiveKind();
  const { notify } = useActivity();
  const [editing, setEditing] = useState(false);
  const [value, setValue] = useState("");
  const [pending, setPending] = useState(false);
  const refresh = () => {
    void client.invalidateQueries({ queryKey: KEYS_KEY });
    void client.invalidateQueries({ queryKey: PRESETS_KEY });
    void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
  };
  const save = async () => {
    setPending(true);
    try {
      await sandboxApi.keySet(name, value);
      setValue("");
      setEditing(false);
      notify({ tone: "ok", title: t("sandboxParts.key.saved", { windows: "Saved {{name}} in Windows Credential Manager", macos: "Saved {{name}} in your Keychain", other: "Saved {{name}} in your keyring" }, { select: platform, name }) }, "success");
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxParts.key.saveFailed", "{{name}} wasn't saved", { name }), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setPending(false);
    }
  };
  const remove = async () => {
    try {
      await sandboxApi.keyDelete(name);
      notify({ tone: "ok", title: t("sandboxParts.key.removed", { windows: "Removed {{name}} from Windows Credential Manager", macos: "Removed {{name}} from your Keychain", other: "Removed {{name}} from your keyring" }, { select: platform, name }) }, "success");
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxParts.key.removeFailed", "{{name}} wasn't removed", { name }), description: (e as EngineErrorPayload).message }, "failure");
    }
  };
  return (
    <li className="key-row">
      <span className="mono key-row-name" translate="no">
        {name}
      </span>
      <Lamp spec={saved ? { tone: "ok", label: t("sandboxParts.key.state.saved", "Saved"), icon: KeyRound } : { tone: "idle", label: t("sandboxParts.key.state.notSaved", "Not saved"), icon: KeyRound }} />
      {usedBy && usedBy.length > 0 && <span className="subtle key-row-users">{usedBy.join(", ")}</span>}
      {editing || !saved ? (
        <div className="key-row-form" role="group" aria-label={t("sandboxParts.key.form", "Save {{name}}", { name })}>
          <TextField className="field" value={value} onChange={setValue}>
            <Label className="visually-hidden">{t("sandboxParts.key.value", "Value of {{name}}", { name })}</Label>
            <Input
              className="input mono"
              type="password"
              placeholder={t("sandboxParts.key.placeholder", "Paste the key…")}
              autoComplete="off"
              spellCheck={false}
              onKeyDown={(event) => {
                // It may sit inside another form, which Enter mustn't submit.
                if (event.key !== "Enter") return;
                event.preventDefault();
                if (value.trim()) void save();
              }}
            />
          </TextField>
          <Button size="sm" isPending={pending} isDisabled={!value.trim()} onPress={() => void save()}>
            {t("sandboxParts.key.save", "Save")}
          </Button>
          {editing && (
            <Button size="sm" variant="quiet" onPress={() => (setEditing(false), setValue(""))}>
              {t("sandboxParts.key.cancel", "Cancel")}
            </Button>
          )}
        </div>
      ) : (
        <span className="key-row-actions">
          <Button size="sm" variant="quiet" onPress={() => setEditing(true)}>
            {t("sandboxParts.key.replace", "Replace…")}
          </Button>
          <Button size="sm" variant="quiet" onPress={() => void remove()}>
            {t("sandboxParts.key.remove", "Remove")}
          </Button>
        </span>
      )}
    </li>
  );
}

/** "Sandbox on Docker Engine" and the like, for the lines that name where it runs. */
export function engineLine(s: Pick<Sandbox, "engine">) {
  return engineNames[s.engine];
}
