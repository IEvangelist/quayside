/**
 * One MCP server in the gateway (Labs flag `mcp-gateway`, docs: mcp-gateway): its tools, each Off,
 * Ask First or Allow, with their calls and errors; what loading its toolset costs an agent; its
 * flight record; its settings and secrets; and where it runs and what it can reach. Nothing polls:
 * the gateway says when something changed.
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Activity, Ban, Box, CircleAlert, Cpu, ExternalLink, FlaskConical, Globe, Hash, KeyRound, LogIn, LogOut, MoreHorizontal, PackageOpen, Power, ServerCog, Timer, Trash2, Wrench } from "lucide-react";
import { useMemo, useState } from "react";
import { Breadcrumb, Breadcrumbs, FieldError, Input, Label, Link, Tab, TabList, TabPanel, Tabs, Text, TextField, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { openUrl } from "@tauri-apps/plugin-opener";
import { DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { NoResults } from "../components/NoResults";
import { FlightRecorder } from "../components/SandboxFlight";
import { ReachList } from "../components/SandboxParts";
import { Section } from "../components/Section";
import { Lamp } from "../components/status";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, SearchFilter, Segmented, SkeletonRows, StopIcon } from "../components/ui";
import { useActivity } from "../lib/activity";
import { engineNames, type EngineErrorPayload } from "../lib/api";
import { useFeatures } from "../lib/features";
import { T } from "../lib/i18n";
import { formatBytes, formatCount, formatDateTime, formatRelative, pluralize } from "../lib/format";
import {
  askedSettings,
  catalogSize,
  flightKey,
  GATEWAY_KEY,
  gatewayApi,
  idleLine,
  nameProblem,
  serverKey,
  serverLamp,
  TOOL_LEVELS,
  toolsLine,
  useGateway,
  useGatewayServer,
  type FlightEvent,
  type GatewayTool,
  type ServerDetail,
  type SettingView,
  type ToolLevel,
} from "../lib/gateway";
import { runtimeLabel } from "../lib/isolation";
import { hostProblem, parseHosts } from "../lib/sandboxes";
import { useUi } from "../lib/ui";

/** A tool's calls in a few words: "12 calls, 1 failed, 340 ms on average". */
function toolStats(t: GatewayTool): string {
  if (!t.calls) return "Not called yet";
  const parts = [pluralize(t.calls, "call")];
  if (t.errors) parts.push(`${formatCount(t.errors)} failed`);
  if (t.averageMs !== null) parts.push(`${formatCount(t.averageMs)} ms on average`);
  return parts.join(", ");
}

function ToolRow({ tool: t, onLevel, busy }: { tool: GatewayTool; onLevel: (level: ToolLevel) => void; busy: boolean }) {
  return (
    <li className="mcp-tool-row" data-level={t.level}>
      <div className="mcp-tool-main">
        <p className="mcp-tool-title">
          <span className="mcp-tool-name mono" translate="no">
            {t.fullName}
          </span>
          {t.title && t.title !== t.name && <span className="mcp-tool-label">{t.title}</span>}
          {t.destructive && (
            <span className="mcp-hint-chip" data-tone="warn" title="The server says this tool can delete or overwrite. Quayside asks every time under Ask First.">
              Destructive, it says
            </span>
          )}
          {t.readOnly && !t.destructive && (
            <span className="mcp-hint-chip" title="The server says this tool only reads. Quayside doesn't rely on it: Ask First still asks.">
              Read-only, it says
            </span>
          )}
        </p>
        {t.description && (
          <p className="mcp-tool-description" title={t.description}>
            {t.description}
          </p>
        )}
        <p className="mcp-tool-stats" data-tone={t.errors ? "warn" : undefined}>
          {toolStats(t)}
          {t.lastMs ? <span className="subtle"> · last {formatRelative(Math.round(t.lastMs / 1000))}</span> : null}
          <span className="subtle"> · {formatBytes(t.schemaBytes)} of arguments</span>
        </p>
      </div>
      <Segmented<ToolLevel> label={`${t.fullName}`} value={t.level} options={TOOL_LEVELS} onChange={onLevel} isDisabled={busy} />
    </li>
  );
}

function ToolsTab({ server, onStart, starting }: { server: ServerDetail; onStart: () => void; starting: boolean }) {
  const client = useQueryClient();
  const { notify } = useActivity();
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState(false);
  const shown = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return q ? server.toolsList.filter((t) => `${t.name} ${t.title ?? ""} ${t.description}`.toLowerCase().includes(q)) : server.toolsList;
  }, [server.toolsList, filter]);

  const setLevel = async (tool: string, level: ToolLevel) => {
    client.setQueryData<ServerDetail>(serverKey(server.id), (d) => (d ? { ...d, toolsList: d.toolsList.map((t) => (tool === "" || t.name === tool ? { ...t, level } : t)) } : d));
    setBusy(true);
    try {
      client.setQueryData(serverKey(server.id), await gatewayApi.setTool(server.id, tool, level));
      void client.invalidateQueries({ queryKey: GATEWAY_KEY, exact: true });
    } catch (e) {
      void client.invalidateQueries({ queryKey: serverKey(server.id) });
      notify({ tone: "danger", title: `Couldn't change ${tool ? `${server.name}.${tool}` : `${server.name}'s tools`}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setBusy(false);
    }
  };

  if (!server.toolsKnown) {
    return (
      <EmptyState
        art={<Wrench size={22} aria-hidden="true" />}
        title="Quayside reads its tools the first time it starts"
        actions={
          server.enabled &&
          server.state !== "needsSecret" &&
          server.state !== "signIn" && (
            <Button variant="primary" icon={PlayIcon} isPending={starting} onPress={onStart}>
              Start Now
            </Button>
          )
        }
      >
        An agent that loads {server.name}'s toolset starts it too. Every tool starts at Ask First; once they're listed here, turn off the ones agents shouldn't use, and allow the ones that may run
        without asking.
      </EmptyState>
    );
  }
  const counts = TOOL_LEVELS.map((l) => ({ ...l, n: server.toolsList.filter((t) => t.level === l.id).length }));
  return (
    <div className="mcp-tools-tab">
      <div className="mcp-tools-bar">
        <p className="mcp-tools-summary">
          {counts.map((c, i) => (
            <span key={c.id} data-level={c.id}>
              {i > 0 && <span aria-hidden="true"> · </span>}
              {formatCount(c.n)} {c.label}
            </span>
          ))}
          {catalogSize(server) && <span className="subtle"> · agents get {catalogSize(server)} when they load it</span>}
        </p>
        <span className="toolbar-spacer" />
        <ActionMenu
          label="Set every tool"
          actions={TOOL_LEVELS.map((l) => ({ id: l.id, label: `Set Every Tool to ${l.label}` }))}
          onAction={(level) => void setLevel("", level as ToolLevel)}
          trigger={
            <Button size="sm" variant="quiet" isDisabled={busy}>
              Set Every Tool…
            </Button>
          }
        />
        {server.toolsList.length > 8 && <SearchFilter label="Filter tools" value={filter} onChange={setFilter} placeholder="Filter tools…" />}
      </div>
      <p className="setting-hint">
        Off hides a tool from agents and refuses it. Ask First asks you in Quayside each time, or once a session. Allow runs it without asking. What a server says about its own tools never changes
        that.
      </p>
      {shown.length === 0 ? (
        <NoResults
          what="tools"
          fact={
            filter.trim() ? (
              <T id="mcpServer.tools.noResults.query" message="No tools match “{{query}}”." values={{ query: <span className="no-results-query">{filter.trim()}</span> }} />
            ) : (
              <T id="mcpServer.tools.noResults.filters" message="No tools match these filters." />
            )
          }
          query={filter}
          onClear={() => setFilter("")}
        />
      ) : (
        <ul className="mcp-tools-list-rows" aria-label={`${server.name}'s tools`}>
          {shown.map((t) => (
            <ToolRow key={t.name} tool={t} busy={busy} onLevel={(level) => void setLevel(t.name, level)} />
          ))}
        </ul>
      )}
      {server.skipped.length > 0 && (
        <details className="ai-disclosure">
          <summary>{pluralize(server.skipped.length, "tool")} Quayside leaves out</summary>
          <ul className="mcp-unsupported">
            {server.skipped.map((s) => (
              <li key={s.name}>
                <span className="mono">{s.name}</span>: {s.reason}
              </li>
            ))}
          </ul>
        </details>
      )}
      {server.fetchedMs && <p className="setting-hint">Listed {formatRelative(Math.round(server.fetchedMs / 1000))}, the last time it started.</p>}
    </div>
  );
}

/** A remote server's record: the calls agents made through the gateway, and when it connected. */
function RemoteRecord({ server }: { server: ServerDetail }) {
  const flight = useQuery({ queryKey: flightKey(server.id), queryFn: () => gatewayApi.flight(server.id), staleTime: 5_000 });
  if (flight.isPending) return <SkeletonRows rows={3} label="Reading the record" />;
  if (flight.error) {
    return (
      <Banner tone="danger" icon={CircleAlert} title="Couldn't read the record">
        {(flight.error as unknown as EngineErrorPayload).message}
      </Banner>
    );
  }
  const events = [...(flight.data?.events ?? [])].reverse();
  if (!events.length) {
    return <EmptyState title="Nothing recorded yet">Every call an agent makes to {server.name}'s tools shows here, with who made it and how you allowed it.</EmptyState>;
  }
  return (
    <ol className="mcp-record" aria-label={`What happened with ${server.name}, newest first`}>
      {events.map((e, i) => (
        <li key={`${e.atMs}-${i}`} className="mcp-record-row">
          <time className="mcp-record-time num" dateTime={new Date(e.atMs).toISOString()}>
            {formatDateTime(Math.round(e.atMs / 1000))}
          </time>
          {recordLine(e)}
        </li>
      ))}
    </ol>
  );
}

function recordLine(e: FlightEvent) {
  if (e.kind === "tool") {
    const t = e as Extract<FlightEvent, { kind: "tool" }>;
    return (
      <span className="mcp-record-what">
        <Lamp spec={t.ok ? { tone: "ok", label: "Ran", icon: Activity } : { tone: "warn", label: t.consent?.startsWith("Allowed") ? "Failed" : "Not run", icon: Ban }} size={12} />
        <span className="mono" translate="no">
          {t.tool}
        </span>
        <span className="subtle">
          {t.by}
          {t.consent ? `, ${t.consent.toLowerCase()}` : ""}
        </span>
      </span>
    );
  }
  const n = e as { by?: string; text?: string };
  return (
    <span className="mcp-record-what">
      <span>{n.text ?? e.kind}</span>
      {n.by && <span className="subtle">{n.by}</span>}
    </span>
  );
}

function SettingRow({ setting: s, draft, onDraft }: { setting: SettingView; draft: string | undefined; onDraft: (v: string) => void }) {
  if (s.secret) {
    return (
      <TextField className="field mcp-setting" value={draft ?? ""} onChange={onDraft} type="password" name={s.key}>
        <Label className="field-label">
          {s.label}
          {s.saved ? <span className="mcp-saved">Saved</span> : s.required ? <span className="mcp-missing">Needed</span> : null}
        </Label>
        <Input className="input mono" placeholder={s.saved ? "Type a new value to replace it" : "Kept in your credential store"} spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {s.description ? `${s.description} ` : ""}Given to this server only, from your credential store.
        </Text>
      </TextField>
    );
  }
  return (
    <TextField className="field mcp-setting" value={draft ?? s.value ?? ""} onChange={onDraft} name={s.key}>
      <Label className="field-label">
        {s.label}
        {s.required && !s.value && !s.default ? <span className="mcp-missing">Needed</span> : null}
      </Label>
      <Input className="input mono" placeholder={s.default ?? undefined} spellCheck={false} autoComplete="off" />
      {s.description && (
        <Text slot="description" className="field-description">
          {s.description}
        </Text>
      )}
    </TextField>
  );
}

function SettingsTab({ server, taken }: { server: ServerDetail; taken: string[] }) {
  const client = useQueryClient();
  const { notify } = useActivity();
  const [name, setName] = useState<string | null>(null);
  const [idle, setIdle] = useState<string | null>(null);
  const [values, setValues] = useState<Record<string, string>>({});
  const [secrets, setSecrets] = useState<Record<string, string>>({});
  const [hostsText, setHostsText] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const asked = askedSettings(server.settings) as SettingView[];
  const hosts = server.sandbox?.hosts ?? [];
  const hostsNow = hostsText === null ? hosts : parseHosts(hostsText);
  const hostIssue = hostsText === null ? null : (hostsNow.map(hostProblem).find(Boolean) ?? null);
  const nameNow = name ?? server.name;
  const problem = name !== null && name !== server.name ? nameProblem(name, taken.filter((t) => t !== server.name)) : null;
  const minutes = idle === null ? server.idleMinutes : Number(idle);
  const idleProblem = !Number.isInteger(minutes) || minutes < 1 || minutes > 1440 ? "Between 1 and 1,440 minutes." : null;
  const changed = name !== null || idle !== null || hostsText !== null || Object.keys(values).length > 0 || Object.keys(secrets).length > 0;

  const save = async () => {
    if (problem || idleProblem || hostIssue) return;
    setSaving(true);
    try {
      await gatewayApi.update(server.id, {
        ...(name !== null && name.trim() !== server.name ? { name: name.trim() } : {}),
        ...(idle !== null ? { idleMinutes: minutes } : {}),
        ...(Object.keys(values).length ? { values } : {}),
        ...(Object.keys(secrets).length ? { secrets } : {}),
        ...(hostsText !== null ? { hosts: hostsNow } : {}),
      });
      const restarts = Object.keys(values).length > 0 || Object.keys(secrets).length > 0 || hostsText !== null;
      setName(null);
      setIdle(null);
      setValues({});
      setSecrets({});
      setHostsText(null);
      notify({ tone: "ok", title: `Saved ${nameNow}'s settings`, description: restarts ? "It starts with them on its next call." : undefined }, "success");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't save ${server.name}'s settings`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setSaving(false);
      void client.invalidateQueries({ queryKey: GATEWAY_KEY });
    }
  };

  return (
    <form
      className="mcp-settings"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <TextField className="field" value={nameNow} onChange={setName} isInvalid={!!problem} name="toolset">
        <Label className="field-label">Toolset name</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          Agents load it by this name and call its tools as {nameNow || "name"}.tool. Renaming forgets what you allowed for this session.
        </Text>
        <FieldError className="field-error">{problem}</FieldError>
      </TextField>
      <TextField className="field" value={idle ?? String(server.idleMinutes)} onChange={setIdle} isInvalid={!!idleProblem} name="idle" inputMode="numeric">
        <Label className="field-label">Stop after this many minutes without a call</Label>
        <Input className="input num mcp-idle-input" />
        <FieldError className="field-error">{idleProblem}</FieldError>
      </TextField>
      {asked.map((s) => (
        <SettingRow
          key={s.key}
          setting={s}
          draft={s.secret ? secrets[s.key] : values[s.key]}
          onDraft={(v) => (s.secret ? setSecrets((m) => ({ ...m, [s.key]: v })) : setValues((m) => ({ ...m, [s.key]: v })))}
        />
      ))}
      {asked.length === 0 && <p className="setting-hint">{server.name} takes no settings of its own.</p>}
      {server.sandbox && (
        <TextField className="field" value={hostsText ?? hosts.join(", ")} onChange={setHostsText} isInvalid={!!hostIssue} name="hosts">
          <Label className="field-label">Hosts it can reach</Label>
          <Input className="input mono" placeholder="None: no network" spellCheck={false} autoComplete="off" />
          <Text slot="description" className="field-description">
            Separate hosts with commas or spaces. *.example.com allows every name under it. Its sandbox reaches nothing else.
          </Text>
          <FieldError className="field-error">{hostIssue}</FieldError>
        </TextField>
      )}
      {server.ignored.length > 0 && (
        <details className="ai-disclosure">
          <summary>What Quayside leaves out of its entry</summary>
          <ul className="mcp-unsupported">
            {server.ignored.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
        </details>
      )}
      <div className="mcp-settings-actions">
        <Button type="submit" variant="primary" isPending={saving} isDisabled={!changed || !!problem || !!idleProblem || !!hostIssue}>
          Save
        </Button>
        {changed && (
          <Button
            onPress={() => {
              setName(null);
              setIdle(null);
              setValues({});
              setSecrets({});
              setHostsText(null);
            }}
          >
            Discard
          </Button>
        )}
        <span className="setting-hint">A change to what it runs with stops it; it starts with the new settings on its next call.</span>
      </div>
    </form>
  );
}

/** Where it runs and what it can reach, from its sandbox; or where a remote server is. */
function WhereSection({ server }: { server: ServerDetail }) {
  if (server.remote) {
    return (
      <Section title="Where it runs">
        <ul className="sandbox-reach">
          <li>
            <Globe size={16} aria-hidden="true" className="subtle" />
            <span>
              Elsewhere, at <span className="mono">{server.sourceLabel}</span>. Quayside sends it the arguments of each call you allow, and only the headers you set or your sign-in.
            </span>
          </li>
        </ul>
      </Section>
    );
  }
  const s = server.sandbox;
  if (!s) return null;
  return (
    <Section
      title="Where it runs"
      actions={
        <Link className="btn btn-sm btn-quiet" href={`/sandboxes/${encodeURIComponent(s.id)}`}>
          <Box size={14} aria-hidden="true" />
          <span className="btn-label">Open Its Sandbox</span>
        </Link>
      }
    >
      <ReachList lines={s.reach} />
      {s.plain && (
        <Banner tone="warn" icon={Cpu} title="It shares the engine's kernel" quiet>
          {s.plain} Its network and folders are limited as above, but a flaw in the kernel would reach past them.
        </Banner>
      )}
    </Section>
  );
}

function GatewayOff() {
  const navigate = useNavigate();
  const { data } = useFeatures();
  const feature = data?.features.find((f) => f.id === "mcp-gateway");
  const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
  return (
    <div className="page">
      <EmptyState
        art={<ServerCog size={22} aria-hidden="true" />}
        title={locked ? "Your organization turned off the MCP gateway" : "The MCP gateway is off"}
        actions={
          !locked && (
            <Button variant="primary" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=mcp-gateway")}>
              Turn On in Labs
            </Button>
          )
        }
      >
        {locked
          ? "Your organization's policy manages it, so it can't be turned on here."
          : "Turned on, Quayside runs MCP servers from the MCP Registry in sandboxes and offers their tools to agents, each tool off, asking first or allowed."}
      </EmptyState>
    </div>
  );
}

export function McpServerPage() {
  const { id: raw = "" } = useParams();
  const id = decodeURIComponent(raw);
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const features = useFeatures();
  const on = !!features.data?.features.find((f) => f.id === "mcp-gateway")?.active;
  const detail = useGatewayServer(id);
  const all = useGateway();
  const [busy, setBusy] = useState<string | null>(null);
  const tab = params.get("tab") ?? "tools";
  const setTab = (k: string) => setParams((p) => (p.set("tab", k), p), { replace: true });

  if (!features.data || (on && detail.isPending)) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label="Loading the MCP server" />
      </div>
    );
  }
  if (!on) return <GatewayOff />;
  const server = detail.data;
  if (!server) {
    return (
      <div className="page">
        <EmptyState
          art={<ServerCog size={22} aria-hidden="true" />}
          title="This MCP server isn't in the gateway"
          actions={
            <Button variant="primary" onPress={() => navigate("/ai?section=mcp-servers")}>
              Back to Agents
            </Button>
          }
        >
          It may have been removed in another window. {(detail.error as unknown as EngineErrorPayload | null)?.message}
        </EmptyState>
      </div>
    );
  }

  const act = async (what: string, work: () => Promise<ServerDetail | void>, failed: string) => {
    setBusy(what);
    try {
      const next = await work();
      if (next) client.setQueryData(serverKey(server.id), next);
    } catch (e) {
      notify({ tone: "danger", title: failed, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setBusy(null);
      void client.invalidateQueries({ queryKey: GATEWAY_KEY });
    }
  };
  const start = () => void act("start", () => gatewayApi.start(server.id), `Couldn't start ${server.name}`);
  const remove = async () => {
    const ok = await confirm({
      title: `Remove ${server.name}?`,
      body: server.remote
        ? "Agents lose its tools, and Quayside forgets its settings, its secrets and your sign-in."
        : "Agents lose its tools. Quayside deletes its sandbox and its flight record, and forgets its settings and secrets. Folders you shared are left as they are.",
      confirmLabel: "Remove Server",
    });
    if (!ok) return;
    try {
      await gatewayApi.remove(server.id);
      void client.invalidateQueries({ queryKey: GATEWAY_KEY });
      notify({ tone: "ok", title: `Removed ${server.name}` }, "success");
      navigate("/ai?section=mcp-servers");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't remove ${server.name}`, description: (e as EngineErrorPayload).message }, "failure");
    }
  };
  const title = server.title || server.name;
  const running = server.state === "running";
  const menu = [
    ...(server.repository ? [{ id: "repo", label: "Open Its Repository", icon: ExternalLink }] : []),
    ...(server.remote && server.signedIn ? [{ id: "signout", label: "Sign Out", icon: LogOut }] : []),
    { id: "toggle", label: server.enabled ? "Turn Off" : "Turn On", icon: Power },
    { id: "remove", label: "Remove Server…", icon: Trash2, danger: true, separatorBefore: true },
  ];
  const taken = (all.data?.servers ?? []).map((s) => s.name);

  return (
    <div className="page page-detail mcp-server-page">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/ai?section=mcp-servers">AI</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{title}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <DetailHeader
        title={title}
        status={
          <>
            <Lamp spec={serverLamp(server)} />
            <span className="mcp-server-toolset mono" translate="no" title={`Agents call its tools as ${server.name}.<tool>`}>
              {server.name}
            </span>
            {server.remote ? <span className="labs-chip stencil remote-chip">Remote</span> : <span className="labs-chip stencil">Sandbox</span>}
            <MetaItem title={server.registry}>
              <span translate="no">{server.publisher}</span>
            </MetaItem>
            <MetaItem>Version {server.version}</MetaItem>
          </>
        }
        actions={
          <>
            <ActionMenu
              label={`${server.name} actions`}
              actions={menu}
              onAction={(a) => {
                if (a === "repo" && server.repository) void openUrl(server.repository);
                else if (a === "signout") void act("signout", () => gatewayApi.signOut(server.id), `Couldn't sign out of ${server.name}`);
                else if (a === "toggle") void act("toggle", () => gatewayApi.update(server.id, { enabled: !server.enabled }).then(() => undefined), `Couldn't turn ${server.name} ${server.enabled ? "off" : "on"}`);
                else if (a === "remove") void remove();
              }}
              trigger={<IconButton icon={MoreHorizontal} label={`More actions for ${server.name}`} />}
            />
            {server.state === "signIn" || (server.remote && server.state === "failed" && !server.signedIn) ? (
              <Button variant="primary" icon={LogIn} isPending={busy === "signin"} onPress={() => void act("signin", () => gatewayApi.signIn(server.id), `Couldn't sign in to ${server.name}`)}>
                Sign In
              </Button>
            ) : running ? (
              <Button icon={StopIcon} isPending={busy === "stop"} onPress={() => void act("stop", () => gatewayApi.stop(server.id), `Couldn't stop ${server.name}`)}>
                Stop
              </Button>
            ) : (
              server.enabled && (
                <Button variant="primary" icon={PlayIcon} isPending={busy === "start" || server.state === "starting"} isDisabled={server.state === "needsSecret"} onPress={start}>
                  Start
                </Button>
              )
            )}
          </>
        }
      />
      {server.state === "failed" && server.detail && (
        <Banner
          tone="danger"
          icon={CircleAlert}
          title={`${server.name} didn't start`}
          actions={
            <Button size="sm" isPending={busy === "start"} onPress={start}>
              Try Again
            </Button>
          }
        >
          <span className="mcp-failure">{server.detail}</span>
        </Banner>
      )}
      {server.state === "needsSecret" && (
        <Banner
          tone="warn"
          icon={KeyRound}
          title={server.detail ?? "It needs a secret before it can start"}
          actions={
            tab !== "settings" && (
              <Button size="sm" onPress={() => setTab("settings")}>
                Open Settings
              </Button>
            )
          }
        >
          Agents see its tools, and a call says what's missing until it's set.
        </Banner>
      )}
      {server.state === "off" && (
        <Banner tone="info" icon={Power} title="Off: agents don't see it" quiet>
          Its tools leave every agent's list, and nothing starts it. Turn it on from the menu, or on the AI page.
        </Banner>
      )}
      <Facts label={`About ${server.name}`}>
        <Fact icon={Wrench} label="Tools">
          {toolsLine(server)}
        </Fact>
        <Fact icon={Hash} label="Tool list size">
          {catalogSize(server) ?? <span className="subtle">Known after its first start</span>}
        </Fact>
        <Fact icon={Activity} label="Calls">
          {server.calls ? pluralize(server.calls, "call") : <span className="subtle">None yet</span>}
        </Fact>
        <Fact icon={PackageOpen} label="Runs">
          <span className="mono truncate fact-line" title={server.sourceLabel}>
            {server.sourceLabel}
          </span>
        </Fact>
        {server.sandbox && (
          <Fact icon={Cpu} label="Kernel">
            {server.sandbox.plain ? <span title={server.sandbox.plain}>Shared with {engineNames[server.sandbox.engine]}</span> : runtimeLabel(server.sandbox.isolation, server.sandbox.runtime)}
          </Fact>
        )}
        <Fact icon={Timer} label="Idle">
          {idleLine(server.idleMinutes)}
          {server.lastStartMs ? <span className="subtle">. Its last start took {(server.lastStartMs / 1000).toFixed(1)} s</span> : null}
        </Fact>
      </Facts>
      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setTab(String(k))}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="MCP server views">
            <Tab id="tools" className="tab">
              Tools{server.toolsKnown ? ` (${server.toolsList.length})` : ""}
            </Tab>
            <Tab id="activity" className="tab">
              Flight Recorder
            </Tab>
            <Tab id="settings" className="tab">
              Settings
            </Tab>
          </TabList>
        </div>
        <TabPanel id="tools" className="tab-panel">
          <ToolsTab server={server} onStart={start} starting={busy === "start" || server.state === "starting"} />
        </TabPanel>
        <TabPanel id="activity" className="tab-panel">
          {server.sandbox ? <FlightRecorder sandbox={{ id: server.sandbox.id, name: server.name, status: running ? "running" : "stopped" }} /> : <RemoteRecord server={server} />}
        </TabPanel>
        <TabPanel id="settings" className="tab-panel">
          <div className="mcp-settings-tab">
            <SettingsTab key={server.id} server={server} taken={taken} />
            <WhereSection server={server} />
          </div>
        </TabPanel>
      </Tabs>
    </div>
  );
}
