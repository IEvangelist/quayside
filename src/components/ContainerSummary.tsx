import { Copy, Eye, EyeOff, HardDrive, Network } from "lucide-react";
import { Children, useMemo, useState, type ReactNode } from "react";
import { Link } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { useMenuScope } from "../lib/contextMenu";
import { formatBytes, formatDateTime, formatRelative, pluralize } from "../lib/format";
import { restartPolicyLabel, summarizeContainer, type EnvEntry } from "../lib/inspect";
import { Button, IconButton } from "./ui";

export function Section({ title, count, actions, children }: { title: string; count?: number; actions?: React.ReactNode; children: React.ReactNode }) {
  return (
    <section className="summary-section" aria-label={title}>
      <header className="summary-head">
        <h2 className="stencil">{title}</h2>
        {count != null && <span className="summary-count num">{count}</span>}
        <span className="toolbar-spacer" />
        {actions}
      </header>
      {children}
    </section>
  );
}

function Empty({ children }: { children: React.ReactNode }) {
  return <p className="summary-empty">{children}</p>;
}

function unixSeconds(iso: string | null) {
  if (!iso) return null;
  const ms = Date.parse(iso);
  return Number.isNaN(ms) ? null : ms / 1000;
}

const MASK = "••••••••";

export function ContainerSummary({ inspect }: { inspect: unknown }) {
  const s = useMemo(() => summarizeContainer(inspect), [inspect]);
  const started = unixSeconds(s.startedAt);
  const finished = unixSeconds(s.finishedAt);

  const runtime: [string, React.ReactNode][] = [
    ["Command", s.command ? <code className="mono">{s.command}</code> : "Image default"],
    ["Working directory", s.workingDir ? <code className="mono">{s.workingDir}</code> : "Image default"],
    ["User", s.user ? <code className="mono">{s.user}</code> : "Image default (usually root)"],
    ["Restart policy", `${restartPolicyLabel[s.restartPolicy] ?? s.restartPolicy}${s.restartCount ? ` · restarted ${pluralize(s.restartCount, "time")}` : ""}`],
    ["CPU limit", s.cpus ? `${Number(s.cpus.toFixed(2))} ${s.cpus === 1 ? "CPU" : "CPUs"}` : "No limit"],
    ["Memory limit", s.memoryBytes ? formatBytes(s.memoryBytes) : "No limit"],
    ["Health check", s.healthcheck ? <code className="mono">{s.healthcheck}</code> : "None"],
    [
      "Last started",
      started ? (
        <span title={formatDateTime(started)}>{formatRelative(started)}</span>
      ) : (
        "Never"
      ),
    ],
  ];
  if (finished) runtime.push(["Last exited", <span title={formatDateTime(finished)}>{`${formatRelative(finished)} with code ${s.exitCode ?? "unknown"}`}</span>]);

  return (
    <div className="summary">
      <Section title="Runtime">
        <dl className="summary-grid">
          {runtime.map(([label, value]) => (
            <div key={label} className="summary-field">
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      </Section>

      <EnvSection env={s.env} />

      <Section title="Mounts" count={s.mounts.length}>
        {s.mounts.length === 0 ? (
          <Empty>Nothing is mounted. Data written inside the container is lost when it's removed.</Empty>
        ) : (
          <table className="kv">
            <thead className="visually-hidden">
              <tr>
                <th>Path in container</th>
                <th>Source</th>
                <th>Access</th>
              </tr>
            </thead>
            <tbody>
              {s.mounts.map((m) => (
                <tr key={m.destination}>
                  <th scope="row" className="mono" translate="no">
                    <span className="kv-key" title={m.destination}>
                      {m.destination}
                    </span>
                  </th>
                  <td>
                    <span className="kv-source">
                      {m.volume ? (
                        <>
                          <HardDrive size={14} aria-hidden="true" className="subtle" />
                          <Link className="link mono" href={`/volumes?q=${encodeURIComponent(m.volume)}`}>
                            {m.volume}
                          </Link>
                        </>
                      ) : (
                        <>
                          <span className="tag">{m.type}</span>
                          <span className="mono" translate="no" title={m.source}>
                            {m.source}
                          </span>
                        </>
                      )}
                    </span>
                  </td>
                  <td className="kv-action">
                    <span className="tag" data-tone={m.readOnly ? "warn" : undefined}>
                      {m.readOnly ? "Read-only" : "Read-write"}
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Section>

      <Section title="Networks" count={s.networks.length}>
        {s.networks.length === 0 ? (
          <Empty>Not connected to any network.</Empty>
        ) : (
          <table className="kv">
            <thead className="visually-hidden">
              <tr>
                <th>Network</th>
                <th>Address</th>
                <th>Gateway</th>
              </tr>
            </thead>
            <tbody>
              {s.networks.map((n) => (
                <tr key={n.name}>
                  <th scope="row">
                    <span className="kv-source">
                      <Network size={14} aria-hidden="true" className="subtle" />
                      <Link className="link" href={`/networks?q=${encodeURIComponent(n.name)}`}>
                        {n.name}
                      </Link>
                    </span>
                  </th>
                  <td className="mono">
                    {n.ip ?? <span className="muted">No address while stopped</span>}
                    {n.aliases.length > 0 && <span className="muted"> · aka {n.aliases.join(", ")}</span>}
                  </td>
                  <td className="mono muted">{n.gateway ? `via ${n.gateway}` : ""}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Section>

      <LabelsSection labels={s.labels} />
    </div>
  );
}

export function EnvSection({ env }: { env: EnvEntry[] }) {
  const { notify } = useActivity();
  const [reveal, setReveal] = useState(false);
  const hasSensitive = env.some((e) => e.sensitive);
  const copy = async (text: string, what: string) => {
    await navigator.clipboard.writeText(text);
    notify({ tone: "ok", title: `Copied ${what}` }, "info");
  };
  return (
    <Section
      title="Environment"
      count={env.length}
      actions={
        hasSensitive && (
          <Button size="sm" variant="quiet" icon={reveal ? EyeOff : Eye} onPress={() => setReveal((v) => !v)}>
            {reveal ? "Hide Secrets" : "Show Secrets"}
          </Button>
        )
      }
    >
      {env.length === 0 ? (
        <Empty>No environment variables.</Empty>
      ) : (
        <table className="kv">
          <tbody>
            {env.map((e) => (
              <KvRow key={e.key} name={e.key} value={e.value} copy={copy}>
                {e.sensitive && !reveal ? <span aria-label="Hidden value">{MASK}</span> : e.value || <span className="muted">(empty)</span>}
                <td className="kv-action">
                  <IconButton size="sm" icon={Copy} label={`Copy ${e.key}`} onPress={() => void copy(`${e.key}=${e.value}`, e.key)} />
                </td>
              </KvRow>
            ))}
          </tbody>
        </table>
      )}
    </Section>
  );
}

/** A name/value row whose context menu copies the value, the name, or both. */
function KvRow({ name, value, copy, children }: { name: string; value: string; copy: (text: string, what: string) => Promise<void>; children: ReactNode }) {
  const [display, ...rest] = Children.toArray(children);
  const scope = useMenuScope({
    label: name,
    actions: [
      { id: "value", label: "Copy Value", icon: Copy, disabled: !value },
      { id: "name", label: "Copy Name", icon: Copy },
      { id: "pair", label: `Copy ${name}=…`, icon: Copy },
    ],
    onAction: (id) => void (id === "value" ? copy(value, `${name}'s value`) : id === "name" ? copy(name, name) : copy(`${name}=${value}`, `${name}=…`)),
  });
  return (
    <tr ref={scope}>
      <th scope="row" className="mono" translate="no">
        <span className="kv-key" title={name}>
          {name}
        </span>
      </th>
      <td className="mono" translate="no">
        {display}
      </td>
      {rest}
    </tr>
  );
}

export function LabelsSection({ labels }: { labels: { key: string; value: string }[] }) {
  const { notify } = useActivity();
  const copy = async (text: string, what: string) => {
    await navigator.clipboard.writeText(text);
    notify({ tone: "ok", title: `Copied ${what}` }, "info");
  };
  return (
    <Section title="Labels" count={labels.length}>
      {labels.length === 0 ? (
        <Empty>No labels.</Empty>
      ) : (
        <table className="kv">
          <tbody>
            {labels.map((l) => (
              <KvRow key={l.key} name={l.key} value={l.value} copy={copy}>
                {l.value || <span className="muted">(empty)</span>}
              </KvRow>
            ))}
          </tbody>
        </table>
      )}
    </Section>
  );
}
