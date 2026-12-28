import { Circle, CircleCheck, CircleX, Info, KeyRound, LoaderCircle, MoveDown, MoveUp, PlugZap, Plus, RefreshCw, ShieldCheck, Trash2, TriangleExclamationPoint } from "lucide-react";
import { Fragment, useEffect, useRef, useState } from "react";
import { Input, Label, Text, TextField } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { api, toEngineError } from "../lib/api";
import {
  dockerTakes,
  healthWord,
  mirrorsApi,
  registryLabel,
  tidyUpstream,
  toSaved,
  usageSentence,
  useMirrorHealth,
  useMirrors,
  useMirrorsSaved,
  withMirror,
  withMirrorMoved,
  withoutMirror,
  type Mirror,
  type MirrorHealth,
  type MirrorRegistry,
  type MirrorReport,
  type MirrorsView,
  type SavedRegistry,
} from "../lib/mirrors";
import { formatFingerprint, type TestStepStatus } from "../lib/network";
import { useUi } from "../lib/ui";
import { LockNote } from "./NetworkSettings";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, FormDialog, IconButton } from "./ui";

/** A mirror's lamp, per the Lamp Rule: a shape and a word. */
export function mirrorLamp(health: MirrorHealth | undefined, checking: boolean): LampSpec {
  const label = healthWord(health);
  if (!health || checking) return { tone: "info", label: checking && health ? label : "Checking", icon: LoaderCircle, spin: true };
  switch (health.health) {
    case "ok":
      return { tone: "ok", label, icon: CircleCheck };
    case "warn":
      return { tone: "warn", label, icon: TriangleExclamationPoint };
    case "down":
      return { tone: "danger", label, icon: CircleX };
  }
}

/** A mirror without its scheme, for labels: `harbor.contoso.com/dockerhub-proxy`. */
const shortUrl = (url: string) => url.replace(/^https?:\/\//, "");

/** A URL that wraps after a slash in a narrow window, between its parts rather than inside a word. */
function wrappable(url: string) {
  const [, scheme = "", rest = url] = /^([a-z]+:\/\/)?(.*)$/i.exec(url) ?? [];
  const parts = rest.split("/");
  return (
    <>
      {scheme}
      {parts.map((part, i) => (
        <Fragment key={i}>
          {part}
          {i < parts.length - 1 && (
            <>
              /<wbr />
            </>
          )}
        </Fragment>
      ))}
    </>
  );
}

/** Saves a new list and shows it everywhere, saying what went wrong when it can't. */
function useSave() {
  const saved = useMirrorsSaved();
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  const save = async (next: SavedRegistry[], failure: string): Promise<MirrorsView | null> => {
    setBusy(true);
    try {
      const view = await mirrorsApi.save(next);
      saved(view);
      return view;
    } catch (e) {
      notify({ tone: "danger", title: failure, description: toEngineError(e).message }, "failure");
      return null;
    } finally {
      setBusy(false);
    }
  };
  return { save, busy };
}

const stepLamp: Record<TestStepStatus, LampSpec> = {
  pending: { tone: "idle", label: "Waiting", icon: Circle },
  running: { tone: "info", label: "Running", icon: LoaderCircle, spin: true },
  pass: { tone: "ok", label: "Passed", icon: CircleCheck },
  warn: { tone: "warn", label: "Warning", icon: TriangleExclamationPoint },
  fail: { tone: "danger", label: "Failed", icon: CircleX },
};

const verdictLook = {
  pass: { tone: "ok", icon: CircleCheck, word: "Works" },
  warn: { tone: "warn", icon: TriangleExclamationPoint, word: "Works, with a warning" },
  fail: { tone: "danger", icon: CircleX, word: "Doesn't work" },
} as const;

function elapsed(ms: number | null): string {
  if (ms == null) return "";
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
}

/** Test: connect, the registry API, then a small image the registry has, as a step timeline with a verdict. */
export function MirrorTest({ upstream, label, url, onClose }: { upstream: string; label: string; url: string; onClose: () => void }) {
  const saved = useMirrorsSaved();
  const { openSignIn } = useUi();
  const { notify } = useActivity();
  const [report, setReport] = useState<MirrorReport | null>(null);
  const [running, setRunning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [trusting, setTrusting] = useState(false);
  const current = useRef<string | null>(null);
  const run = async () => {
    if (current.current) void api.cancelJob(current.current);
    const jobId = crypto.randomUUID();
    current.current = jobId;
    setRunning(jobId);
    setError(null);
    setReport(null);
    // A run that another replaced, or that the row closed, no longer speaks for the mirror.
    const mine = () => current.current === jobId;
    try {
      const done = await mirrorsApi.test(upstream, url, jobId, (r) => mine() && setReport(r));
      if (mine()) setReport(done);
    } catch (e) {
      const err = toEngineError(e);
      if (mine() && err.code !== "cancelled") setError(err.message);
    } finally {
      if (mine()) {
        current.current = null;
        setRunning(null);
      }
    }
  };
  useEffect(() => {
    void run();
    return () => {
      if (current.current) void api.cancelJob(current.current);
      current.current = null;
    };
    // Runs once for the mirror it opened on; Test Again runs it after that.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const verdict = report?.verdict ?? null;
  const look = verdict && verdict.status in verdictLook ? verdictLook[verdict.status as keyof typeof verdictLook] : null;
  const latest = report ? [...report.steps].reverse().find((s) => s.status !== "pending" && s.status !== "running") : undefined;
  const certificate = verdict?.certificate ?? null;
  const host = shortUrl(url).split("/")[0];
  const trust = async () => {
    if (!certificate) return;
    setTrusting(true);
    try {
      saved(await mirrorsApi.trust(certificate.fingerprint));
      notify({ tone: "ok", title: `Added ${certificate.subject}`, description: "Quayside trusts it now. Testing again." }, "success");
      void run();
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't add the certificate", description: toEngineError(e).message }, "failure");
    } finally {
      setTrusting(false);
    }
  };
  return (
    <div className="mirror-test" role="group" aria-label={`Test of ${shortUrl(url)} as a mirror of ${label}`}>
      <p className="visually-hidden" role="status">
        {verdict && look ? `${look.word}. ${verdict.summary}` : latest ? `${latest.title}: ${stepLamp[latest.status].label}. ${latest.summary}` : running ? `Testing ${shortUrl(url)}` : ""}
      </p>
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
      {verdict && look && (
        <Banner
          tone={look.tone}
          icon={look.icon}
          title={`${look.word}: ${verdict.summary}`}
          quiet
          actions={
            (verdict.action === "signIn" && (
              <Button size="sm" variant="primary" icon={KeyRound} onPress={() => openSignIn(host)}>
                Sign In to {host}…
              </Button>
            )) ||
            (verdict.action === "trustCertificate" && certificate && (
              <Button size="sm" variant="primary" icon={ShieldCheck} isPending={trusting} onPress={() => void trust()}>
                Add This Certificate
              </Button>
            )) ||
            undefined
          }
        >
          {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
          {certificate && (
            <p className="trace-fix">
              {certificate.subject}, SHA-256 <span className="mono">{formatFingerprint(certificate.fingerprint, 8)}</span>
            </p>
          )}
        </Banner>
      )}
      {report && (
        <ol className="steps trace-steps" aria-label={`Steps of the test of ${shortUrl(url)}`} aria-busy={!!running || undefined}>
          {report.steps.map((step, i) => (
            <li key={step.id} className="step trace-step" data-status={step.status}>
              <div className="step-row">
                <Lamp spec={stepLamp[step.status]} hideLabel />
                <span className="step-index num">{i + 1}</span>
                <span className="trace-step-text">
                  <span className="trace-step-title">{step.title}</span>
                  {step.summary && <span className="trace-step-summary">{step.summary}</span>}
                  {step.detail && <span className="trace-step-summary">{step.detail}</span>}
                </span>
                <span className="step-time num">{elapsed(step.elapsedMs)}</span>
              </div>
            </li>
          ))}
        </ol>
      )}
      <div className="network-actions">
        {running ? (
          <Button size="sm" icon={CircleX} onPress={() => void api.cancelJob(running)}>
            Cancel Test
          </Button>
        ) : (
          <>
            <Button size="sm" icon={RefreshCw} onPress={() => void run()}>
              Test Again
            </Button>
            <Button size="sm" variant="quiet" onPress={onClose}>
              Close Test
            </Button>
          </>
        )}
      </div>
    </div>
  );
}

function MirrorRow({
  registry,
  mirror,
  index,
  health,
  checking,
  busy,
  onMove,
  onRemove,
}: {
  registry: MirrorRegistry;
  mirror: Mirror;
  index: number;
  health: MirrorHealth | undefined;
  checking: boolean;
  busy: boolean;
  onMove: (by: -1 | 1) => void;
  onRemove: () => void;
}) {
  const [testing, setTesting] = useState(false);
  const name = shortUrl(mirror.url);
  const usage = usageSentence(mirror.usage);
  const last = index === registry.mirrors.length - 1;
  return (
    <li className="network-cert mirror-row" data-mirror={mirror.url}>
      <span className="mirror-order num" aria-hidden="true">
        {index + 1}
      </span>
      <span className="network-cert-text">
        <span className="engine-network-head">
          <span className="network-cert-name mono" translate="no" title={mirror.url}>
            {wrappable(mirror.url)}
          </span>
          <Lamp spec={mirrorLamp(health, checking)} />
        </span>
        <span className="subtle engine-network-summary">{health ? health.summary : "Checking that it answers…"}</span>
        {usage && <span className="subtle">{usage}</span>}
        {registry.upstream === "docker.io" && !dockerTakes(registry, mirror) && (
          <span className="setting-hint network-note engine-network-note">
            <Info size={14} aria-hidden="true" /> Docker Engine takes a mirror only at a registry's root, so it skips this one. Quayside and Podman use it.
          </span>
        )}
      </span>
      <span className="network-cert-actions">
        <Button size="sm" icon={PlugZap} isDisabled={testing} aria-label={`Test ${name}`} onPress={() => setTesting(true)}>
          Test
        </Button>
        {!registry.locked && (
          <>
            <IconButton label={`Move ${name} up`} icon={MoveUp} isDisabled={busy || index === 0} onPress={() => onMove(-1)} />
            <IconButton label={`Move ${name} down`} icon={MoveDown} isDisabled={busy || last} onPress={() => onMove(1)} />
            <IconButton label={`Remove ${name}`} icon={Trash2} isDisabled={busy} onPress={onRemove} />
          </>
        )}
      </span>
      {testing && (
        <div className="mirror-row-test">
          <MirrorTest upstream={registry.upstream} label={registry.label} url={mirror.url} onClose={() => setTesting(false)} />
        </div>
      )}
    </li>
  );
}

/** A field that adds a mirror to a registry's list, with Test to try it first. */
function AddMirror({ registry, view }: { registry: MirrorRegistry; view: MirrorsView }) {
  const done = useMirrorsSaved();
  const [busy, setBusy] = useState(false);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState<string | null>(null);
  const add = async () => {
    const url = text.trim();
    if (!url) return;
    setBusy(true);
    setError(null);
    try {
      done(await mirrorsApi.save(withMirror(toSaved(view), registry.upstream, url)));
      setText("");
      setTesting(null);
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(false);
    }
  };
  const hint =
    registry.upstream === "docker.io"
      ? "Such as your company's Harbor or Artifactory, with its project's path, or mirror.gcr.io, Google's copy of popular Docker Hub images."
      : `Such as a Harbor or Artifactory project that mirrors ${registry.upstream}, with its path.`;
  return (
    <form
      className="mirror-add"
      onSubmit={(e) => {
        e.preventDefault();
        void add();
      }}
    >
      <TextField
        className="field mirror-add-field"
        value={text}
        onChange={(v) => {
          setText(v);
          setError(null);
        }}
        isInvalid={!!error}
        isDisabled={busy}
      >
        <Label className="field-label">Add a mirror for {registry.label}</Label>
        <div className="mirror-add-control">
          <Input className="input mono" placeholder={registry.upstream === "docker.io" ? "https://mirror.gcr.io" : "https://harbor.contoso.com/project"} spellCheck={false} autoComplete="off" />
          <Button size="sm" icon={PlugZap} isDisabled={!text.trim() || busy} aria-label={`Test the new mirror for ${registry.label}`} onPress={() => setTesting(text.trim())}>
            Test
          </Button>
          <Button size="sm" variant="primary" icon={Plus} type="submit" isPending={busy} isDisabled={!text.trim()}>
            Add
          </Button>
        </div>
        <Text slot="description" className="field-description">
          {hint}
        </Text>
        {error && (
          <Text slot="errorMessage" className="field-error">
            {error}
          </Text>
        )}
      </TextField>
      {testing && <MirrorTest key={testing} upstream={registry.upstream} label={registry.label} url={testing} onClose={() => setTesting(null)} />}
    </form>
  );
}

/** One registry: its mirrors in the order Quayside tries them, then the field that adds one. */
function MirrorGroup({ registry, view, health, checking }: { registry: MirrorRegistry; view: MirrorsView; health: MirrorHealth[] | undefined; checking: boolean }) {
  const { save, busy } = useSave();
  const list = useRef<HTMLOListElement>(null);
  const [moved, setMoved] = useState<{ url: string; by: -1 | 1 } | null>(null);
  // After a move, focus stays on the same button of the mirror that moved, so the keys can keep
  // moving it; at the end of the list, where that button is disabled, it goes to the other one.
  useEffect(() => {
    if (!moved) return;
    const row = list.current?.querySelector<HTMLElement>(`[data-mirror="${CSS.escape(moved.url)}"]`);
    const named = (end: string) => row?.querySelector<HTMLButtonElement>(`button[aria-label$="${end}"]:not([disabled])`);
    (moved.by < 0 ? (named(" up") ?? named(" down")) : (named(" down") ?? named(" up")))?.focus();
  }, [moved, view]);
  const move = async (mirror: Mirror, by: -1 | 1) => {
    if (await save(withMirrorMoved(toSaved(view), registry.upstream, mirror.url, by), `Couldn't move ${shortUrl(mirror.url)}`)) setMoved({ url: mirror.url, by });
  };
  const remove = (mirror: Mirror) => void save(withoutMirror(toSaved(view), registry.upstream, mirror.url), `Couldn't remove ${shortUrl(mirror.url)}`);
  const headingId = `mirrors-${registry.upstream.replace(/[^a-z0-9]/gi, "-")}`;
  return (
    <div className="mirror-group" role="group" aria-labelledby={headingId}>
      <div className="mirror-group-head">
        <span id={headingId} className="mirror-group-name">
          {registry.label}
        </span>
        {registry.label !== registry.upstream && (
          <span className="mono subtle" translate="no">
            {registry.upstream}
          </span>
        )}
        {registry.locked && <LockNote />}
      </div>
      {registry.mirrors.length > 0 ? (
        <ol ref={list} className="network-cert-list mirror-list" aria-label={`${registry.label}'s mirrors, in the order Quayside tries them`}>
          {registry.mirrors.map((m, i) => (
            <MirrorRow
              key={m.url}
              registry={registry}
              mirror={m}
              index={i}
              health={health?.find((h) => h.url === m.url && h.upstream === registry.upstream)}
              checking={checking}
              busy={busy}
              onMove={(by) => void move(m, by)}
              onRemove={() => remove(m)}
            />
          ))}
        </ol>
      ) : (
        <p className="setting-hint">No mirrors yet, so {registry.label} images come straight from {registry.label}.</p>
      )}
      {!registry.locked && <AddMirror registry={registry} view={view} />}
    </div>
  );
}

/** Mirror Another Registry…: a registry and its first mirror. */
function AddRegistry({ view }: { view: MirrorsView }) {
  const done = useMirrorsSaved();
  const [open, setOpen] = useState(false);
  const [upstream, setUpstream] = useState("");
  const [mirror, setMirror] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      done(await mirrorsApi.save(withMirror(toSaved(view), tidyUpstream(upstream) || upstream.trim(), mirror)));
      setUpstream("");
      setMirror("");
      return true;
    } catch (e) {
      setError(toEngineError(e).message);
      return false;
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <div className="network-actions">
        <Button size="sm" icon={Plus} onPress={() => setOpen(true)}>
          Mirror Another Registry…
        </Button>
      </div>
      <FormDialog isOpen={open} onOpenChange={setOpen} title="Mirror another registry" submitLabel="Add Mirror" isPending={busy} onSubmit={submit}>
        <p className="muted">Quayside tries the mirror before the registry for every image from it. Podman takes mirrors for any registry; Docker Engine only for Docker Hub.</p>
        <TextField className="field" value={upstream} onChange={setUpstream} isRequired autoFocus>
          <Label className="field-label">Registry</Label>
          <Input className="input mono" placeholder="ghcr.io" spellCheck={false} autoComplete="off" />
        </TextField>
        <TextField className="field" value={mirror} onChange={setMirror} isRequired>
          <Label className="field-label">Mirror</Label>
          <Input className="input mono" placeholder="https://harbor.contoso.com/ghcr-proxy" spellCheck={false} autoComplete="off" />
        </TextField>
        {error && (
          <p className="field-error" role="alert">
            {error}
          </p>
        )}
      </FormDialog>
    </>
  );
}

/** Settings > Registries > Mirrors: each registry's mirrors, their health, and what Quayside's reads found there. */
export function RegistryMirrors() {
  const mirrors = useMirrors();
  const view = mirrors.data;
  const health = useMirrorHealth(!!view && view.registries.length > 0);
  if (!view) {
    return <p className="setting-hint">{mirrors.error ? `Quayside couldn't read the mirrors: ${toEngineError(mirrors.error).message}` : "Reading the mirrors…"}</p>;
  }
  // Docker Hub is where most pulls start, so its list is always here to add to.
  const hub: MirrorRegistry = { upstream: "docker.io", label: registryLabel("docker.io"), mirrors: [], locked: false, source: null };
  const registries = view.registries.some((r) => r.upstream === "docker.io") ? view.registries : [hub, ...view.registries];
  return (
    <div className="mirrors">
      {view.policy && !view.policy.locked && view.registries.length > 0 && (
        <p className="setting-hint network-note">
          <Info size={14} aria-hidden="true" /> Your organization set these mirrors as a starting point. Change them as you need.
        </p>
      )}
      {registries.map((r) => (
        <MirrorGroup key={r.upstream} registry={r} view={view} health={health.data} checking={health.isFetching} />
      ))}
      <AddRegistry view={view} />
    </div>
  );
}
