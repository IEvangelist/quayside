import { useQuery, useQueryClient } from "@tanstack/react-query";
import { BellOff, BellRing, CircleDashed, Eye, Pause, Pencil, Plus, Trash2, Webhook } from "lucide-react";
import { useEffect, useId, useState, type ReactNode } from "react";
import { Dialog, Form, Heading, Input, Label, Modal, ModalOverlay, Switch, Text, TextField } from "react-aria-components";
import { Link } from "react-router";
import { formatCount, formatRelative } from "../../lib/format";
import {
  ALERTS_KEY,
  alertsApi,
  firingHref,
  firingSentence,
  ruleState,
  rulesFor,
  useAlerts,
  whenWords,
  type AlertDraft,
  type AlertRuleView,
  type AlertsView,
  type AlertWhen,
  type RuleState,
  type WebhookDelivery,
} from "../../lib/logalerts";
import { logQueryApi, type QueryError, type QueryScope } from "../../lib/logquery";
import { Lamp, type LampSpec } from "../status";
import { Button, IconButton, Segmented } from "../ui";
import { QueryField } from "./QueryField";

/** What a Logs tab's rules are about: a container (maybe in an app), an app, or a Kubernetes app, which rules don't cover. */
export type AlertTarget = { kind: "container"; name: string; app: string | null } | { kind: "app"; name: string } | { kind: "kube"; name: string };

export const KUBE_REASON = "Alert rules follow containers on the engine; Kubernetes apps aren't covered yet.";

const STATE_LAMPS: Record<RuleState, LampSpec> = {
  watching: { tone: "ok", label: "Watching", icon: Eye },
  waiting: { tone: "idle", label: "Waits for it to run", icon: CircleDashed },
  fired: { tone: "danger", label: "Fired", icon: BellRing },
  paused: { tone: "idle", label: "Paused", icon: Pause },
  off: { tone: "idle", label: "Off", icon: BellOff },
};

const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });

function useDebounced<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(timer);
  }, [value, ms]);
  return settled;
}

function list(items: string[]): string {
  if (items.length <= 1) return items.join("");
  return `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;
}

function Delivery({ delivery }: { delivery: WebhookDelivery }) {
  return delivery.ok ? (
    <span className="alert-delivery" data-tone="ok">
      Delivered{delivery.status ? ` (${delivery.status})` : ""} in {formatCount(Math.round(delivery.tookMs))} ms
    </span>
  ) : (
    <span className="alert-delivery" data-tone="danger">
      Not delivered: {delivery.error ?? (delivery.status ? `the server answered ${delivery.status}` : "no answer")}
    </span>
  );
}

interface Editing {
  id: string | null;
  name: string;
  /** For a container in an app: the container alone, or the whole app. */
  onApp: boolean;
  query: string;
  kind: AlertWhen["kind"];
  count: string;
  minutes: string;
  enabled: boolean;
  /** "keep" while a saved webhook stays as it is. */
  hook: "none" | "keep" | "set";
  host: string | null;
  url: string;
  lines: boolean;
}

const whole = (s: string) => (/^\d+$/.test(s.trim()) ? Number(s.trim()) : NaN);

function draftOf(e: Editing, scope: QueryScope): AlertDraft {
  const count = whole(e.count);
  const minutes = whole(e.minutes);
  return {
    id: e.id,
    name: e.name,
    scope,
    query: e.query,
    when: e.kind === "atLeast" ? { kind: "atLeast", count, minutes } : { kind: "none", minutes },
    enabled: e.enabled,
    webhook: e.hook === "none" ? { kind: "none" } : e.hook === "keep" ? { kind: "keep", lines: e.lines } : { kind: "set", url: e.url.trim(), lines: e.lines },
  };
}

function Editor({
  target,
  view,
  start,
  onDone,
  onCancel,
}: {
  target: Exclude<AlertTarget, { kind: "kube" }>;
  view: string;
  start: Editing;
  onDone: (view: AlertsView) => void;
  onCancel: () => void;
}) {
  const [e, setE] = useState(start);
  const set = (patch: Partial<Editing>) => setE((x) => ({ ...x, ...patch }));
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [test, setTest] = useState<WebhookDelivery | null>(null);
  const uid = useId();
  const app = target.kind === "app" ? target.name : target.app;
  const scope: QueryScope = e.onApp && app ? { kind: "app", name: app } : { kind: "container", name: target.name };

  const query = useDebounced(e.query, 250);
  const check = useQuery({ queryKey: ["log-query-check", query], queryFn: () => logQueryApi.check(query), staleTime: Infinity });
  const queryError: QueryError | null = check.data?.error ?? null;
  const queryProblem = queryError?.message ?? (check.data?.hasTime ? "A rule counts within its own minutes, so leave @ times out of its query." : null);
  const count = whole(e.count);
  const minutes = whole(e.minutes);
  const countOk = e.kind === "none" || (count >= 1 && count <= 10_000);
  const minutesOk = minutes >= 1 && minutes <= 1_440;
  const urlOk = e.hook !== "set" || /^https:\/\/[^\s/]+/i.test(e.url.trim());
  const when: AlertWhen | null = countOk && minutesOk ? (e.kind === "atLeast" ? { kind: "atLeast", count, minutes } : { kind: "none", minutes }) : null;
  const ready = !!e.name.trim() && !!query.trim() && check.isSuccess && !queryProblem && !check.data?.empty && !!when && urlOk && query === e.query;

  const previewWhen = useDebounced(when, 250);
  const preview = useQuery({
    queryKey: ["log-alert-preview", view, query, previewWhen],
    queryFn: () => alertsApi.preview(view, query, previewWhen!),
    enabled: !!previewWhen && check.isSuccess && !queryProblem && !check.data?.empty,
    staleTime: 5_000,
  });

  const save = async () => {
    if (!ready) return;
    setSaving(true);
    setError(null);
    try {
      onDone(await alertsApi.save(draftOf(e, scope)));
    } catch (err) {
      setError((err as { message?: string }).message ?? "Quayside couldn't save the rule.");
    } finally {
      setSaving(false);
    }
  };

  const sendTest = async () => {
    setTesting(true);
    setTest(null);
    try {
      setTest(await alertsApi.test(draftOf(e, scope)));
    } catch (err) {
      setTest({ at: Date.now(), ok: false, tookMs: 0, error: (err as { message?: string }).message });
    } finally {
      setTesting(false);
    }
  };

  let previewText: ReactNode = null;
  const p = preview.data;
  if (p && p.from != null && p.to != null) {
    const span = `from ${clock.format(p.from)} to ${clock.format(p.to)}`;
    const times = p.firings.map((t) => clock.format(t));
    previewText =
      p.count === 0
        ? `On the lines this tab holds (${span}), it wouldn't have fired. ${formatCount(p.matches)} ${p.matches === 1 ? "line matches" : "lines match"}.`
        : `On the lines this tab holds (${span}), it would have fired ${p.count === 1 ? "once" : `${formatCount(p.count)} times`}: at ${list(times)}${p.count > times.length ? " and later" : ""}.`;
  } else if (p) {
    previewText = "This tab has no timed lines yet to try the rule on.";
  }

  return (
    <Form
      className="alert-editor"
      onSubmit={(ev) => {
        ev.preventDefault();
        void save();
      }}
    >
      <TextField className="field" value={e.name} onChange={(name) => set({ name })} maxLength={80} autoFocus isRequired>
        <Label className="field-label">Name</Label>
        <Input className="input" placeholder="Checkout errors" autoComplete="off" />
      </TextField>
      <div className="field">
        <span className="field-label" id={`${uid}-query`}>
          Lines to look for
        </span>
        <QueryField label="Lines to look for" value={e.query} onChange={(q) => set({ query: q })} error={queryError} errorId={`${uid}-query-error`} view={view} />
        {queryProblem && e.query.trim() !== "" ? (
          <p className="field-error" id={`${uid}-query-error`}>
            {queryProblem}
          </p>
        ) : (
          <p className="field-description">The same query as the Logs tab, without a time range.</p>
        )}
      </div>
      {app && target.kind === "container" && (
        <div className="field">
          <span className="field-label">Watch</span>
          <Segmented
            label="Watch"
            value={e.onApp ? "app" : "container"}
            options={[
              { id: "container", label: target.name },
              { id: "app", label: `Every container in ${app}` },
            ]}
            onChange={(v) => set({ onApp: v === "app" })}
          />
        </div>
      )}
      <fieldset className="alert-when">
        <legend className="field-label">Fire when</legend>
        <Segmented
          label="Fire when"
          value={e.kind}
          options={[
            { id: "atLeast", label: "Lines match" },
            { id: "none", label: "No line matches" },
          ]}
          onChange={(kind) => set({ kind })}
        />
        <div className="alert-when-row">
          {e.kind === "atLeast" ? (
            <>
              <TextField className="alert-number" value={e.count} onChange={(count) => set({ count })} isInvalid={!countOk} aria-label="Lines">
                <Input className="input num" inputMode="numeric" />
              </TextField>
              <span>or more {count === 1 ? "line matches" : "lines match"} within</span>
            </>
          ) : (
            <span>none match for</span>
          )}
          <TextField className="alert-number" value={e.minutes} onChange={(m) => set({ minutes: m })} isInvalid={!minutesOk} aria-label="Minutes">
            <Input className="input num" inputMode="numeric" />
          </TextField>
          <span>{minutes === 1 ? "minute" : "minutes"}</span>
        </div>
        {(!countOk || !minutesOk) && <p className="field-error">{!countOk ? "Count from 1 to 10,000 lines." : "Pick from 1 minute to 1,440 (a day)."}</p>}
        <p className="alert-preview" role="status">
          {previewText}
        </p>
      </fieldset>
      <fieldset className="alert-webhook">
        <legend className="field-label">Webhook</legend>
        <Switch
          className="switch"
          isSelected={e.hook !== "none"}
          onChange={(on) => set({ hook: on ? (e.host ? "keep" : "set") : "none" })}
        >
          <span className="switch-track" aria-hidden="true">
            <span className="switch-thumb" />
          </span>
          Call a webhook when it fires
        </Switch>
        {e.hook === "keep" && (
          <p className="alert-webhook-saved">
            <Webhook size={14} aria-hidden="true" />
            Calls <span className="mono">{e.host}</span>
            <Button size="sm" variant="quiet" onPress={() => set({ hook: "set", url: "" })}>
              Change Address
            </Button>
          </p>
        )}
        {e.hook === "set" && (
          <TextField className="field" value={e.url} onChange={(url) => set({ url })} isInvalid={e.url.trim() !== "" && !urlOk} type="url">
            <Label className="field-label">Address</Label>
            <Input className="input mono" placeholder="https://hooks.example.com/…" autoComplete="off" spellCheck={false} />
            <Text slot="description" className="field-description">
              HTTPS only. Quayside keeps it in this computer's credential store and sends it through your proxy settings.
            </Text>
          </TextField>
        )}
        {e.hook !== "none" && (
          <>
            <Switch className="switch" isSelected={e.lines} onChange={(lines) => set({ lines })}>
              <span className="switch-track" aria-hidden="true">
                <span className="switch-thumb" />
              </span>
              Send the matching lines, with secrets masked
            </Switch>
            <p className="field-description">{e.lines ? "The call carries the rule, the count and up to 5 lines." : "The call carries the rule and the count, never the lines."}</p>
            <span className="alert-test">
              <Button size="sm" isPending={testing} isDisabled={e.hook === "set" && (!urlOk || !e.url.trim())} onPress={() => void sendTest()}>
                Send Test
              </Button>
              <span role="status">{test && <Delivery delivery={test} />}</span>
            </span>
          </>
        )}
      </fieldset>
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
      <div className="dialog-actions alert-editor-actions">
        <Button onPress={onCancel}>Back to Rules</Button>
        <Button type="submit" variant="primary" isDisabled={!ready} isPending={saving}>
          {e.id ? "Save Rule" : "Add Rule"}
        </Button>
      </div>
    </Form>
  );
}

function RuleRow({ rule, on, now, onEdit, onView, onFail }: { rule: AlertRuleView; on: boolean; now: number; onEdit: () => void; onView: (v: AlertsView) => void; onFail: (e: unknown) => void }) {
  const [confirming, setConfirming] = useState(false);
  const state = ruleState(rule, on, now);
  const fired = rule.status.fired.slice(0, 3);
  const where = rule.scope.kind === "app" ? `every container in ${rule.scope.name}` : rule.scope.name;
  return (
    <li className="alert-rule" data-state={state}>
      <div className="alert-rule-head">
        <span className="alert-rule-name truncate">{rule.name}</span>
        <Lamp spec={STATE_LAMPS[state]} size={12} />
        <span className="toolbar-spacer" />
        <Switch
          className="switch"
          isSelected={rule.enabled}
          aria-label={`Run ${rule.name}`}
          onChange={(enabled) => void alertsApi.toggle(rule.id, enabled).then(onView, onFail)}
        >
          <span className="switch-track" aria-hidden="true">
            <span className="switch-thumb" />
          </span>
        </Switch>
        <IconButton size="sm" icon={Pencil} label={`Edit ${rule.name}`} onPress={onEdit} />
        <IconButton size="sm" icon={Trash2} label={`Remove ${rule.name}`} onPress={() => setConfirming(true)} />
      </div>
      <p className="alert-rule-when">
        {whenWords(rule.when).replace(/^./, (c) => c.toUpperCase())} of <code translate="no">{rule.query}</code> on {where}
      </p>
      {(rule.status.following.length > 0 || rule.webhook) && (
        <p className="alert-rule-meta">
          {rule.status.following.length > 0 && <span>Following {list(rule.status.following)}</span>}
          {rule.webhook && (
            <span>
              <Webhook size={12} aria-hidden="true" /> Calls <span className="mono">{rule.webhook.host}</span>
              {rule.status.webhook && (
                <>
                  {" · "}
                  <Delivery delivery={rule.status.webhook} />
                </>
              )}
            </span>
          )}
        </p>
      )}
      {fired.length > 0 && (
        <ul className="alert-firings">
          {fired.map((f) => (
            <li key={f.at}>
              <span className="alert-firing-time" title={new Date(f.at).toLocaleString()}>
                {formatRelative(f.at / 1000, now)}
              </span>
              <span className="alert-firing-text">{firingSentence(f)}</span>
              <Link className="link" to={firingHref(f)}>
                View Logs
              </Link>
            </li>
          ))}
        </ul>
      )}
      {confirming && (
        <div className="alert-confirm" role="group" aria-label={`Remove ${rule.name}?`}>
          <span>Remove {rule.name}? Its history goes with it.</span>
          <Button size="sm" autoFocus onPress={() => setConfirming(false)}>
            Cancel
          </Button>
          <Button size="sm" variant="danger" onPress={() => void alertsApi.remove(rule.id).then(onView, onFail)}>
            Remove
          </Button>
        </div>
      )}
    </li>
  );
}

const fresh = (query: string, onApp: boolean): Editing => ({
  id: null,
  name: "",
  onApp,
  query,
  kind: "atLeast",
  count: "5",
  minutes: "5",
  enabled: true,
  hook: "none",
  host: null,
  url: "",
  lines: false,
});

function fromRule(rule: AlertRuleView): Editing {
  return {
    id: rule.id,
    name: rule.name,
    onApp: rule.scope.kind === "app",
    query: rule.query,
    kind: rule.when.kind,
    count: rule.when.kind === "atLeast" ? String(rule.when.count) : "5",
    minutes: String(rule.when.minutes),
    enabled: rule.enabled,
    hook: rule.webhook ? "keep" : "none",
    host: rule.webhook?.host ?? null,
    url: "",
    lines: rule.webhook?.lines ?? false,
  };
}

/**
 * Alert rules for a container or an app (Labs flag `log-alerts`): a dialog from the Logs tab's
 * Rules button. It lists the rules with what each is doing, and edits one with a dry run over the
 * lines the tab holds.
 */
export default function AlertRules({ target, view, query, onClose }: { target: AlertTarget; view: string; query: string; onClose: () => void }) {
  const alerts = useAlerts(true);
  const client = useQueryClient();
  const [editing, setEditing] = useState<Editing | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, []);
  const kube = target.kind === "kube";
  const rules = kube ? [] : rulesFor(alerts.data, target.kind === "container" ? target.name : null, target.kind === "container" ? target.app : target.name);
  const on = alerts.data?.on ?? false;
  const title = editing ? (editing.id ? `Edit ${editing.name || "rule"}` : "New alert rule") : `Alert rules for ${target.name}`;
  const startQuery = query.trim();
  const onView = (v: AlertsView) => {
    client.setQueryData(ALERTS_KEY, v);
    setProblem(null);
  };
  const onFail = (e: unknown) => setProblem((e as { message?: string }).message ?? "Quayside couldn't change the rule.");

  return (
    <ModalOverlay className="modal-overlay" isOpen isDismissable={!editing} onOpenChange={(open) => !open && onClose()}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog alert-rules">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {title}
              </Heading>
              {kube ? (
                <>
                  <p className="dialog-body">{KUBE_REASON} The query field, the summary and saved queries all work here.</p>
                  <div className="dialog-actions">
                    <Button autoFocus onPress={close}>
                      Close
                    </Button>
                  </div>
                </>
              ) : editing ? (
                <Editor
                  target={target}
                  view={view}
                  start={editing}
                  onCancel={() => setEditing(null)}
                  onDone={(v) => {
                    onView(v);
                    setEditing(null);
                  }}
                />
              ) : (
                <>
                  <p className="alert-rules-lead">
                    While a rule's container runs, Quayside follows its logs in the background and tells you when the rule fires, here and with a notification.
                    {target.kind === "container" && target.app && ` Rules on ${target.app} show here too.`}
                  </p>
                  {problem && (
                    <p className="field-error" role="alert">
                      {problem}
                    </p>
                  )}
                  {alerts.isPending ? (
                    <p className="subtle">Loading rules…</p>
                  ) : rules.length === 0 ? (
                    <div className="alert-rules-empty">
                      <BellRing size={20} aria-hidden="true" />
                      <p>
                        No rules yet. A rule is a query and a threshold: at least 5 errors in 5 minutes, or no heartbeat for 10.
                        {startQuery && " New Rule starts from the query in the field."}
                      </p>
                    </div>
                  ) : (
                    <ul className="alert-rule-list">
                      {rules.map((r) => (
                        <RuleRow key={r.id} rule={r} on={on} now={now} onEdit={() => setEditing(fromRule(r))} onView={onView} onFail={onFail} />
                      ))}
                    </ul>
                  )}
                  <div className="dialog-actions">
                    <Button onPress={close}>Close</Button>
                    <Button variant="primary" icon={Plus} autoFocus={rules.length === 0} onPress={() => setEditing(fresh(startQuery, target.kind === "app"))}>
                      New Rule
                    </Button>
                  </div>
                </>
              )}
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
