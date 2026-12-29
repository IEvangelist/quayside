import { Copy, Eye, EyeOff, HardDrive, Network } from "lucide-react";
import { Children, useMemo, useState, type ReactNode } from "react";
import { Link } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { Section } from "./Section";
import { useMenuScope } from "../lib/contextMenu";
import { formatBytes, formatDateTime, formatRelative } from "../lib/format";
import { useT } from "../lib/i18n";
import { restartPolicyLabel, summarizeContainer, type EnvEntry } from "../lib/inspect";
import { useActiveKind } from "../lib/engine";
import { kernelText } from "../lib/isolation";
import { Button, IconButton } from "./ui";

export { Section } from "./Section";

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
  const t = useT();
  const s = useMemo(() => summarizeContainer(inspect), [inspect]);
  const engine = useActiveKind();
  const started = unixSeconds(s.startedAt);
  const finished = unixSeconds(s.finishedAt);
  const imageDefault = t("containerSummary.runtime.imageDefault", "Image default");
  const noLimit = t("containerSummary.runtime.noLimit", "No limit");

  const runtime: [string, React.ReactNode][] = [
    [t("containerSummary.runtime.command", "Command"), s.command ? <code className="mono">{s.command}</code> : imageDefault],
    [t("containerSummary.runtime.kernel", "Kernel"), kernelText(engine, s.runtime)],
    [t("containerSummary.runtime.workingDir", "Working directory"), s.workingDir ? <code className="mono">{s.workingDir}</code> : imageDefault],
    [t("containerSummary.runtime.user", "User"), s.user ? <code className="mono">{s.user}</code> : t("containerSummary.runtime.userDefault", "Image default (usually root)")],
    [
      t("containerSummary.runtime.restartPolicy", "Restart policy"),
      `${restartPolicyLabel[s.restartPolicy] ?? s.restartPolicy}${s.restartCount ? ` · ${t("containerSummary.runtime.restarted", { one: "restarted {{count}} time", other: "restarted {{count}} times" }, { count: s.restartCount })}` : ""}`,
    ],
    [t("containerSummary.runtime.cpuLimit", "CPU limit"), s.cpus ? t("containerSummary.runtime.cpus", { one: "{{count}} CPU", other: "{{count}} CPUs" }, { count: Number(s.cpus.toFixed(2)) }) : noLimit],
    [t("containerSummary.runtime.memoryLimit", "Memory limit"), s.memoryBytes ? formatBytes(s.memoryBytes) : noLimit],
    [t("containerSummary.runtime.healthCheck", "Health check"), s.healthcheck ? <code className="mono">{s.healthcheck}</code> : t("containerSummary.runtime.noHealthCheck", "None")],
    [
      t("containerSummary.runtime.lastStarted", "Last started"),
      started ? (
        <span title={formatDateTime(started)}>{formatRelative(started)}</span>
      ) : (
        t("containerSummary.runtime.neverStarted", "Never")
      ),
    ],
  ];
  if (finished)
    runtime.push([
      t("containerSummary.runtime.lastExited", "Last exited"),
      <span title={formatDateTime(finished)}>
        {s.exitCode != null
          ? t("containerSummary.runtime.exited", "{{ago}} with code {{code}}", { ago: formatRelative(finished), code: String(s.exitCode) })
          : t("containerSummary.runtime.exitedUnknown", "{{ago}} with code unknown", { ago: formatRelative(finished) })}
      </span>,
    ]);

  return (
    <div className="summary">
      <Section id="runtime" title={t("containerSummary.runtime.title", "Runtime")}>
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

      <Section id="mounts" title={t("containerSummary.mounts.title", "Mounts")} count={s.mounts.length}>
        {s.mounts.length === 0 ? (
          <Empty>{t("containerSummary.mounts.empty", "Nothing is mounted. Data written inside the container is lost when it's removed.")}</Empty>
        ) : (
          <table className="kv">
            <thead className="visually-hidden">
              <tr>
                <th>{t("containerSummary.mounts.path", "Path in container")}</th>
                <th>{t("containerSummary.mounts.source", "Source")}</th>
                <th>{t("containerSummary.mounts.access", "Access")}</th>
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
                      {m.readOnly ? t("containerSummary.mounts.readOnly", "Read-only") : t("containerSummary.mounts.readWrite", "Read-write")}
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Section>

      <Section id="networks" title={t("containerSummary.networks.title", "Networks")} count={s.networks.length}>
        {s.networks.length === 0 ? (
          <Empty>{t("containerSummary.networks.empty", "Not connected to any network.")}</Empty>
        ) : (
          <table className="kv">
            <thead className="visually-hidden">
              <tr>
                <th>{t("containerSummary.networks.network", "Network")}</th>
                <th>{t("containerSummary.networks.address", "Address")}</th>
                <th>{t("containerSummary.networks.gateway", "Gateway")}</th>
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
                    {n.ip ?? <span className="muted">{t("containerSummary.networks.noAddress", "No address while stopped")}</span>}
                    {n.aliases.length > 0 && <span className="muted"> · {t("containerSummary.networks.aliases", "aka {{aliases}}", { aliases: n.aliases.join(", ") })}</span>}
                  </td>
                  <td className="mono muted">{n.gateway ? t("containerSummary.networks.via", "via {{gateway}}", { gateway: n.gateway }) : ""}</td>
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
  const t = useT();
  const { notify } = useActivity();
  const [reveal, setReveal] = useState(false);
  const hasSensitive = env.some((e) => e.sensitive);
  const copy = async (text: string, title: string) => {
    await navigator.clipboard.writeText(text);
    notify({ tone: "ok", title }, "info");
  };
  return (
    <Section
      id="environment"
      title={t("containerSummary.env.title", "Environment")}
      count={env.length}
      actions={
        hasSensitive && (
          <Button size="sm" variant="quiet" icon={reveal ? EyeOff : Eye} onPress={() => setReveal((v) => !v)}>
            {reveal ? t("containerSummary.env.hide", "Hide Secrets") : t("containerSummary.env.show", "Show Secrets")}
          </Button>
        )
      }
    >
      {env.length === 0 ? (
        <Empty>{t("containerSummary.env.empty", "No environment variables.")}</Empty>
      ) : (
        <table className="kv">
          <tbody>
            {env.map((e) => (
              <KvRow key={e.key} name={e.key} value={e.value} copy={copy}>
                {e.sensitive && !reveal ? <span aria-label={t("containerSummary.env.hidden", "Hidden value")}>{MASK}</span> : e.value || <span className="muted">{t("containerSummary.emptyValue", "(empty)")}</span>}
                <td className="kv-action">
                  <IconButton size="sm" icon={Copy} label={t("containerSummary.env.copy", "Copy {{name}}", { name: e.key })} onPress={() => void copy(`${e.key}=${e.value}`, t("containerSummary.copied", "Copied {{name}}", { name: e.key }))} />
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
function KvRow({ name, value, copy, children }: { name: string; value: string; copy: (text: string, title: string) => Promise<void>; children: ReactNode }) {
  const t = useT();
  const [display, ...rest] = Children.toArray(children);
  const scope = useMenuScope({
    label: name,
    actions: [
      { id: "value", label: t("containerSummary.menu.copyValue", "Copy Value"), icon: Copy, disabled: !value },
      { id: "name", label: t("containerSummary.menu.copyName", "Copy Name"), icon: Copy },
      { id: "pair", label: t("containerSummary.menu.copyPair", "Copy {{name}}=…", { name }), icon: Copy },
    ],
    onAction: (id) =>
      void (id === "value"
        ? copy(value, t("containerSummary.copiedValue", "Copied {{name}}'s value", { name }))
        : id === "name"
          ? copy(name, t("containerSummary.copied", "Copied {{name}}", { name }))
          : copy(`${name}=${value}`, t("containerSummary.copied", "Copied {{name}}", { name: `${name}=…` }))),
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
  const t = useT();
  const { notify } = useActivity();
  const copy = async (text: string, title: string) => {
    await navigator.clipboard.writeText(text);
    notify({ tone: "ok", title }, "info");
  };
  return (
    <Section id="labels" title={t("containerSummary.labels.title", "Labels")} count={labels.length}>
      {labels.length === 0 ? (
        <Empty>{t("containerSummary.labels.empty", "No labels.")}</Empty>
      ) : (
        <table className="kv">
          <tbody>
            {labels.map((l) => (
              <KvRow key={l.key} name={l.key} value={l.value} copy={copy}>
                {l.value || <span className="muted">{t("containerSummary.emptyValue", "(empty)")}</span>}
              </KvRow>
            ))}
          </tbody>
        </table>
      )}
    </Section>
  );
}
