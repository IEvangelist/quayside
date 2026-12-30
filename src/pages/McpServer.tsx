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
import { formatBytes, formatDateTime, formatRelative } from "../lib/format";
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
import { T, useLanguage, useT, type Translate } from "../lib/i18n";
import { runtimeLabel } from "../lib/isolation";
import { hostProblem, parseHosts } from "../lib/sandboxes";
import { useUi } from "../lib/ui";

/** A tool's calls in a few words: "12 calls, 1 failed, 340 ms on average". */
function toolStats(tool: GatewayTool, t: Translate, tag: string): string {
  if (!tool.calls) return t("mcpServer.tool.notCalled", "Not called yet");
  const parts = [t("mcpServer.tool.calls", { one: "{{count}} call", other: "{{count}} calls" }, { count: tool.calls })];
  if (tool.errors) parts.push(t("mcpServer.tool.failed", { one: "{{count}} failed", other: "{{count}} failed" }, { count: tool.errors }));
  if (tool.averageMs !== null) parts.push(t("mcpServer.tool.average", "{{ms}} ms on average", { ms: tool.averageMs }));
  return new Intl.ListFormat(tag, { style: "short", type: "unit" }).format(parts);
}

function ToolRow({ tool, onLevel, busy }: { tool: GatewayTool; onLevel: (level: ToolLevel) => void; busy: boolean }) {
  const t = useT();
  const { tag } = useLanguage();
  return (
    <li className="mcp-tool-row" data-level={tool.level}>
      <div className="mcp-tool-main">
        <p className="mcp-tool-title">
          <span className="mcp-tool-name mono" translate="no">
            {tool.fullName}
          </span>
          {tool.title && tool.title !== tool.name && <span className="mcp-tool-label">{tool.title}</span>}
          {tool.destructive && (
            <span className="mcp-hint-chip" data-tone="warn" title={t("mcpServer.tool.destructive.title", "The server says this tool can delete or overwrite. Quayside asks every time under Ask First.")}>
              {t("mcpServer.tool.destructive.label", "Destructive, it says")}
            </span>
          )}
          {tool.readOnly && !tool.destructive && (
            <span className="mcp-hint-chip" title={t("mcpServer.tool.readOnly.title", "The server says this tool only reads. Quayside doesn't rely on it: Ask First still asks.")}>
              {t("mcpServer.tool.readOnly.label", "Read-only, it says")}
            </span>
          )}
        </p>
        {tool.description && (
          <p className="mcp-tool-description" title={tool.description}>
            {tool.description}
          </p>
        )}
        <p className="mcp-tool-stats" data-tone={tool.errors ? "warn" : undefined}>
          {toolStats(tool, t, tag)}
          {tool.lastMs ? <span className="subtle"> · {t("mcpServer.tool.lastCall", "last {{when}}", { when: formatRelative(Math.round(tool.lastMs / 1000)) })}</span> : null}
          <span className="subtle"> · {t("mcpServer.tool.schema", "{{size}} of arguments", { size: formatBytes(tool.schemaBytes) })}</span>
        </p>
      </div>
      <Segmented<ToolLevel> label={`${tool.fullName}`} value={tool.level} options={TOOL_LEVELS} onChange={onLevel} isDisabled={busy} />
    </li>
  );
}

function ToolsTab({ server, onStart, starting }: { server: ServerDetail; onStart: () => void; starting: boolean }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState(false);
  const shown = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return q ? server.toolsList.filter((tool) => `${tool.name} ${tool.title ?? ""} ${tool.description}`.toLowerCase().includes(q)) : server.toolsList;
  }, [server.toolsList, filter]);

  const setLevel = async (tool: string, level: ToolLevel) => {
    client.setQueryData<ServerDetail>(serverKey(server.id), (d) => (d ? { ...d, toolsList: d.toolsList.map((each) => (tool === "" || each.name === tool ? { ...each, level } : each)) } : d));
    setBusy(true);
    try {
      client.setQueryData(serverKey(server.id), await gatewayApi.setTool(server.id, tool, level));
      void client.invalidateQueries({ queryKey: GATEWAY_KEY, exact: true });
    } catch (e) {
      void client.invalidateQueries({ queryKey: serverKey(server.id) });
      notify(
        {
          tone: "danger",
          title: tool ? t("mcpServer.tools.changeFailed", "Couldn't change {{tool}}", { tool: `${server.name}.${tool}` }) : t("mcpServer.tools.changeAllFailed", "Couldn't change {{name}}'s tools", { name: server.name }),
          description: (e as EngineErrorPayload).message,
        },
        "failure",
      );
    } finally {
      setBusy(false);
    }
  };

  if (!server.toolsKnown) {
    return (
      <EmptyState
        art={<Wrench size={22} aria-hidden="true" />}
        title={t("mcpServer.tools.unknown.title", "Quayside reads its tools the first time it starts")}
        actions={
          server.enabled &&
          server.state !== "needsSecret" &&
          server.state !== "signIn" && (
            <Button variant="primary" icon={PlayIcon} isPending={starting} onPress={onStart}>
              {t("mcpServer.tools.unknown.start", "Start Now")}
            </Button>
          )
        }
      >
        {t(
          "mcpServer.tools.unknown.body",
          "An agent that loads {{name}}'s toolset starts it too. Every tool starts at Ask First; once they're listed here, turn off the ones agents shouldn't use, and allow the ones that may run without asking.",
          { name: server.name },
        )}
      </EmptyState>
    );
  }
  const counts = TOOL_LEVELS.map((l) => ({ ...l, n: server.toolsList.filter((tool) => tool.level === l.id).length }));
  const size = catalogSize(server);
  return (
    <div className="mcp-tools-tab">
      <div className="mcp-tools-bar">
        <p className="mcp-tools-summary">
          {counts.map((c, i) => (
            <span key={c.id} data-level={c.id}>
              {i > 0 && <span aria-hidden="true"> · </span>}
              {t("mcpServer.tools.levelCount", "{{count}} {{level}}", { count: c.n, level: c.label })}
            </span>
          ))}
          {size && <span className="subtle"> · {t("mcpServer.tools.catalogSize", "agents get {{size}} when they load it", { size })}</span>}
        </p>
        <span className="toolbar-spacer" />
        <ActionMenu
          label={t("mcpServer.tools.setEvery.label", "Set every tool")}
          actions={TOOL_LEVELS.map((l) => ({
            id: l.id,
            label: t(
              "mcpServer.tools.setEvery.to",
              { off: "Set Every Tool to Off", ask: "Set Every Tool to Ask First", allow: "Set Every Tool to Allow", other: "Set Every Tool to {{level}}" },
              { select: l.id, level: l.label },
            ),
          }))}
          onAction={(level) => void setLevel("", level as ToolLevel)}
          trigger={
            <Button size="sm" variant="quiet" isDisabled={busy}>
              {t("mcpServer.tools.setEvery.trigger", "Set Every Tool…")}
            </Button>
          }
        />
        {server.toolsList.length > 8 && (
          <SearchFilter label={t("mcpServer.tools.filter.label", "Filter tools")} value={filter} onChange={setFilter} placeholder={t("mcpServer.tools.filter.placeholder", "Filter tools…")} />
        )}
      </div>
      <p className="setting-hint">
        {t(
          "mcpServer.tools.levelsHint",
          "Off hides a tool from agents and refuses it. Ask First asks you in Quayside each time, or once a session. Allow runs it without asking. What a server says about its own tools never changes that.",
        )}
      </p>
      {shown.length === 0 ? (
        <NoResults
          what="tools"
          fact={
            filter.trim() ? (
              <T id="mcpServer.tools.noResults.query" message="No tools match “{{query}}”." values={{ query: <span className="no-results-query">{filter.trim()}</span> }} />
            ) : (
              t("mcpServer.tools.noResults.filters", "No tools match these filters.")
            )
          }
          query={filter}
          onClear={() => setFilter("")}
        />
      ) : (
        <ul className="mcp-tools-list-rows" aria-label={t("mcpServer.tools.label", "{{name}}'s tools", { name: server.name })}>
          {shown.map((tool) => (
            <ToolRow key={tool.name} tool={tool} busy={busy} onLevel={(level) => void setLevel(tool.name, level)} />
          ))}
        </ul>
      )}
      {server.skipped.length > 0 && (
        <details className="ai-disclosure">
          <summary>{t("mcpServer.tools.skipped", { one: "{{count}} tool Quayside leaves out", other: "{{count}} tools Quayside leaves out" }, { count: server.skipped.length })}</summary>
          <ul className="mcp-unsupported">
            {server.skipped.map((s) => (
              <li key={s.name}>
                <span className="mono">{s.name}</span>: {s.reason}
              </li>
            ))}
          </ul>
        </details>
      )}
      {server.fetchedMs && <p className="setting-hint">{t("mcpServer.tools.listed", "Listed {{when}}, the last time it started.", { when: formatRelative(Math.round(server.fetchedMs / 1000)) })}</p>}
    </div>
  );
}

/** A remote server's record: the calls agents made through the gateway, and when it connected. */
function RemoteRecord({ server }: { server: ServerDetail }) {
  const t = useT();
  const flight = useQuery({ queryKey: flightKey(server.id), queryFn: () => gatewayApi.flight(server.id), staleTime: 5_000 });
  if (flight.isPending) return <SkeletonRows rows={3} label={t("mcpServer.record.reading", "Reading the record")} />;
  if (flight.error) {
    return (
      <Banner tone="danger" icon={CircleAlert} title={t("mcpServer.record.readFailed", "Couldn't read the record")}>
        {(flight.error as unknown as EngineErrorPayload).message}
      </Banner>
    );
  }
  const events = [...(flight.data?.events ?? [])].reverse();
  if (!events.length) {
    return (
      <EmptyState title={t("mcpServer.record.empty.title", "Nothing recorded yet")}>
        {t("mcpServer.record.empty.body", "Every call an agent makes to {{name}}'s tools shows here, with who made it and how you allowed it.", { name: server.name })}
      </EmptyState>
    );
  }
  return (
    <ol className="mcp-record" aria-label={t("mcpServer.record.label", "What happened with {{name}}, newest first", { name: server.name })}>
      {events.map((e, i) => (
        <li key={`${e.atMs}-${i}`} className="mcp-record-row">
          <time className="mcp-record-time num" dateTime={new Date(e.atMs).toISOString()}>
            {formatDateTime(Math.round(e.atMs / 1000))}
          </time>
          {recordLine(e, t)}
        </li>
      ))}
    </ol>
  );
}

function recordLine(e: FlightEvent, t: Translate) {
  if (e.kind === "tool") {
    const call = e as Extract<FlightEvent, { kind: "tool" }>;
    // i18n-ignore: the consent the gateway records, in its English words.
    const allowed = call.consent?.startsWith("Allowed");
    return (
      <span className="mcp-record-what">
        <Lamp
          spec={
            call.ok
              ? { tone: "ok", label: t("mcpServer.record.ran", "Ran"), icon: Activity }
              : { tone: "warn", label: allowed ? t("mcpServer.record.failed", "Failed") : t("mcpServer.record.notRun", "Not run"), icon: Ban }
          }
          size={12}
        />
        <span className="mono" translate="no">
          {call.tool}
        </span>
        <span className="subtle">
          {call.by}
          {call.consent ? `, ${call.consent.toLowerCase()}` : ""}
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
  const t = useT();
  if (s.secret) {
    return (
      <TextField className="field mcp-setting" value={draft ?? ""} onChange={onDraft} type="password" name={s.key}>
        <Label className="field-label">
          {s.label}
          {s.saved ? <span className="mcp-saved">{t("mcpServer.settings.field.saved", "Saved")}</span> : s.required ? <span className="mcp-missing">{t("mcpServer.settings.field.needed", "Needed")}</span> : null}
        </Label>
        <Input
          className="input mono"
          placeholder={s.saved ? t("mcpServer.settings.secret.replace", "Type a new value to replace it") : t("mcpServer.settings.secret.kept", "Kept in your credential store")}
          spellCheck={false}
          autoComplete="off"
        />
        <Text slot="description" className="field-description">
          {s.description ? `${s.description} ` : ""}
          {t("mcpServer.settings.secret.given", "Given to this server only, from your credential store.")}
        </Text>
      </TextField>
    );
  }
  return (
    <TextField className="field mcp-setting" value={draft ?? s.value ?? ""} onChange={onDraft} name={s.key}>
      <Label className="field-label">
        {s.label}
        {s.required && !s.value && !s.default ? <span className="mcp-missing">{t("mcpServer.settings.field.needed", "Needed")}</span> : null}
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
  const t = useT();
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
  const problem = name !== null && name !== server.name ? nameProblem(name, taken.filter((other) => other !== server.name)) : null;
  const minutes = idle === null ? server.idleMinutes : Number(idle);
  const idleProblem = !Number.isInteger(minutes) || minutes < 1 || minutes > 1440 ? t("mcpServer.settings.idle.range", "Between {{min}} and {{max}} minutes.", { min: 1, max: 1440 }) : null;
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
      notify(
        {
          tone: "ok",
          title: t("mcpServer.settings.saved", "Saved {{name}}'s settings", { name: nameNow }),
          description: restarts ? t("mcpServer.settings.savedRestart", "It starts with them on its next call.") : undefined,
        },
        "success",
      );
    } catch (e) {
      notify({ tone: "danger", title: t("mcpServer.settings.saveFailed", "Couldn't save {{name}}'s settings", { name: server.name }), description: (e as EngineErrorPayload).message }, "failure");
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
        <Label className="field-label">{t("mcpServer.settings.toolset.label", "Toolset name")}</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {t("mcpServer.settings.toolset.hint", "Agents load it by this name and call its tools as {{name}}.tool. Renaming forgets what you allowed for this session.", {
            name: nameNow || t("mcpServer.settings.toolset.emptyName", "name"),
          })}
        </Text>
        <FieldError className="field-error">{problem}</FieldError>
      </TextField>
      <TextField className="field" value={idle ?? String(server.idleMinutes)} onChange={setIdle} isInvalid={!!idleProblem} name="idle" inputMode="numeric">
        <Label className="field-label">{t("mcpServer.settings.idle.label", "Stop after this many minutes without a call")}</Label>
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
      {asked.length === 0 && <p className="setting-hint">{t("mcpServer.settings.none", "{{name}} takes no settings of its own.", { name: server.name })}</p>}
      {server.sandbox && (
        <TextField className="field" value={hostsText ?? hosts.join(", ")} onChange={setHostsText} isInvalid={!!hostIssue} name="hosts">
          <Label className="field-label">{t("mcpServer.settings.hosts.label", "Hosts it can reach")}</Label>
          <Input className="input mono" placeholder={t("mcpServer.settings.hosts.placeholder", "None: no network")} spellCheck={false} autoComplete="off" />
          <Text slot="description" className="field-description">
            {t("mcpServer.settings.hosts.hint", "Separate hosts with commas or spaces. {{example}} allows every name under it. Its sandbox reaches nothing else.", { example: "*.example.com" })}
          </Text>
          <FieldError className="field-error">{hostIssue}</FieldError>
        </TextField>
      )}
      {server.ignored.length > 0 && (
        <details className="ai-disclosure">
          <summary>{t("mcpServer.settings.ignored", "What Quayside leaves out of its entry")}</summary>
          <ul className="mcp-unsupported">
            {server.ignored.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
        </details>
      )}
      <div className="mcp-settings-actions">
        <Button type="submit" variant="primary" isPending={saving} isDisabled={!changed || !!problem || !!idleProblem || !!hostIssue}>
          {t("mcpServer.settings.save", "Save")}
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
            {t("mcpServer.settings.discard", "Discard")}
          </Button>
        )}
        <span className="setting-hint">{t("mcpServer.settings.restartHint", "A change to what it runs with stops it; it starts with the new settings on its next call.")}</span>
      </div>
    </form>
  );
}

/** Where it runs and what it can reach, from its sandbox; or where a remote server is. */
function WhereSection({ server }: { server: ServerDetail }) {
  const t = useT();
  if (server.remote) {
    return (
      <Section title={t("mcpServer.where.title", "Where it runs")}>
        <ul className="sandbox-reach">
          <li>
            <Globe size={16} aria-hidden="true" className="subtle" />
            <span>
              <T
                id="mcpServer.where.remote"
                message="Elsewhere, at {{address}}. Quayside sends it the arguments of each call you allow, and only the headers you set or your sign-in."
                values={{ address: <span className="mono">{server.sourceLabel}</span> }}
              />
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
      title={t("mcpServer.where.title", "Where it runs")}
      actions={
        <Link className="btn btn-sm btn-quiet" href={`/sandboxes/${encodeURIComponent(s.id)}`}>
          <Box size={14} aria-hidden="true" />
          <span className="btn-label">{t("mcpServer.where.openSandbox", "Open Its Sandbox")}</span>
        </Link>
      }
    >
      <ReachList lines={s.reach} />
      {s.plain && (
        <Banner tone="warn" icon={Cpu} title={t("mcpServer.where.plain.title", "It shares the engine's kernel")} quiet>
          {s.plain} {t("mcpServer.where.plain.body", "Its network and folders are limited as above, but a flaw in the kernel would reach past them.")}
        </Banner>
      )}
    </Section>
  );
}

function GatewayOff() {
  const t = useT();
  const navigate = useNavigate();
  const { data } = useFeatures();
  const feature = data?.features.find((f) => f.id === "mcp-gateway");
  const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
  return (
    <div className="page">
      <EmptyState
        art={<ServerCog size={22} aria-hidden="true" />}
        title={locked ? t("mcpServer.off.lockedTitle", "Your organization turned off the MCP gateway") : t("mcpServer.off.title", "The MCP gateway is off")}
        actions={
          !locked && (
            <Button variant="primary" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=mcp-gateway")}>
              {t("mcpServer.off.turnOn", "Turn On in Labs")}
            </Button>
          )
        }
      >
        {locked
          ? t("mcpServer.off.lockedBody", "Your organization's policy manages it, so it can't be turned on here.")
          : t("mcpServer.off.body", "Turned on, Quayside runs MCP servers from the MCP Registry in sandboxes and offers their tools to agents, each tool off, asking first or allowed.")}
      </EmptyState>
    </div>
  );
}

export function McpServerPage() {
  const t = useT();
  const { locale } = useLanguage();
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
        <SkeletonRows rows={3} label={t("mcpServer.loading", "Loading the MCP server")} />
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
          title={t("mcpServer.missing.title", "This MCP server isn't in the gateway")}
          actions={
            <Button variant="primary" onPress={() => navigate("/ai?section=mcp-servers")}>
              {t("mcpServer.missing.back", "Back to Agents")}
            </Button>
          }
        >
          {t("mcpServer.missing.body", "It may have been removed in another window.")} {(detail.error as unknown as EngineErrorPayload | null)?.message}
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
  const start = () => void act("start", () => gatewayApi.start(server.id), t("mcpServer.actions.startFailed", "Couldn't start {{name}}", { name: server.name }));
  const remove = async () => {
    const ok = await confirm({
      title: t("mcpServer.remove.title", "Remove {{name}}?", { name: server.name }),
      body: server.remote
        ? t("mcpServer.remove.bodyRemote", "Agents lose its tools, and Quayside forgets its settings, its secrets and your sign-in.")
        : t("mcpServer.remove.body", "Agents lose its tools. Quayside deletes its sandbox and its flight record, and forgets its settings and secrets. Folders you shared are left as they are."),
      confirmLabel: t("mcpServer.remove.confirm", "Remove Server"),
    });
    if (!ok) return;
    try {
      await gatewayApi.remove(server.id);
      void client.invalidateQueries({ queryKey: GATEWAY_KEY });
      notify({ tone: "ok", title: t("mcpServer.remove.done", "Removed {{name}}", { name: server.name }) }, "success");
      navigate("/ai?section=mcp-servers");
    } catch (e) {
      notify({ tone: "danger", title: t("mcpServer.remove.failed", "Couldn't remove {{name}}", { name: server.name }), description: (e as EngineErrorPayload).message }, "failure");
    }
  };
  const title = server.title || server.name;
  const running = server.state === "running";
  const menu = [
    ...(server.repository ? [{ id: "repo", label: t("mcpServer.menu.repository", "Open Its Repository"), icon: ExternalLink }] : []),
    ...(server.remote && server.signedIn ? [{ id: "signout", label: t("mcpServer.menu.signOut", "Sign Out"), icon: LogOut }] : []),
    { id: "toggle", label: server.enabled ? t("mcpServer.menu.turnOff", "Turn Off") : t("mcpServer.menu.turnOn", "Turn On"), icon: Power },
    { id: "remove", label: t("mcpServer.menu.remove", "Remove Server…"), icon: Trash2, danger: true, separatorBefore: true },
  ];
  const taken = (all.data?.servers ?? []).map((s) => s.name);

  return (
    <div className="page page-detail mcp-server-page">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/ai?section=mcp-servers">{t("mcpServer.crumbs.ai", "AI")}</Link>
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
            <span className="mcp-server-toolset mono" translate="no" title={t("mcpServer.header.toolset", "Agents call its tools as {{name}}.<tool>", { name: server.name })}>
              {server.name}
            </span>
            {server.remote ? (
              <span className="labs-chip stencil remote-chip">{t("mcpServer.header.remote", "Remote")}</span>
            ) : (
              <span className="labs-chip stencil">{t("mcpServer.header.sandbox", "Sandbox")}</span>
            )}
            <MetaItem title={server.registry}>
              <span translate="no">{server.publisher}</span>
            </MetaItem>
            <MetaItem>{t("mcpServer.header.version", "Version {{version}}", { version: server.version })}</MetaItem>
          </>
        }
        actions={
          <>
            <ActionMenu
              label={t("mcpServer.header.actions", "{{name}} actions", { name: server.name })}
              actions={menu}
              onAction={(a) => {
                if (a === "repo" && server.repository) void openUrl(server.repository);
                else if (a === "signout") void act("signout", () => gatewayApi.signOut(server.id), t("mcpServer.actions.signOutFailed", "Couldn't sign out of {{name}}", { name: server.name }));
                else if (a === "toggle")
                  void act(
                    "toggle",
                    () => gatewayApi.update(server.id, { enabled: !server.enabled }).then(() => undefined),
                    server.enabled ? t("mcpServer.actions.turnOffFailed", "Couldn't turn {{name}} off", { name: server.name }) : t("mcpServer.actions.turnOnFailed", "Couldn't turn {{name}} on", { name: server.name }),
                  );
                else if (a === "remove") void remove();
              }}
              trigger={<IconButton icon={MoreHorizontal} label={t("mcpServer.header.more", "More actions for {{name}}", { name: server.name })} />}
            />
            {server.state === "signIn" || (server.remote && server.state === "failed" && !server.signedIn) ? (
              <Button
                variant="primary"
                icon={LogIn}
                isPending={busy === "signin"}
                onPress={() => void act("signin", () => gatewayApi.signIn(server.id), t("mcpServer.actions.signInFailed", "Couldn't sign in to {{name}}", { name: server.name }))}
              >
                {t("mcpServer.actions.signIn", "Sign In")}
              </Button>
            ) : running ? (
              <Button icon={StopIcon} isPending={busy === "stop"} onPress={() => void act("stop", () => gatewayApi.stop(server.id), t("mcpServer.actions.stopFailed", "Couldn't stop {{name}}", { name: server.name }))}>
                {t("mcpServer.actions.stop", "Stop")}
              </Button>
            ) : (
              server.enabled && (
                <Button variant="primary" icon={PlayIcon} isPending={busy === "start" || server.state === "starting"} isDisabled={server.state === "needsSecret"} onPress={start}>
                  {t("mcpServer.actions.start", "Start")}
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
          title={t("mcpServer.failed.title", "{{name}} didn't start", { name: server.name })}
          actions={
            <Button size="sm" isPending={busy === "start"} onPress={start}>
              {t("mcpServer.failed.retry", "Try Again")}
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
          title={server.detail ?? t("mcpServer.needsSecret.title", "It needs a secret before it can start")}
          actions={
            tab !== "settings" && (
              <Button size="sm" onPress={() => setTab("settings")}>
                {t("mcpServer.needsSecret.open", "Open Settings")}
              </Button>
            )
          }
        >
          {t("mcpServer.needsSecret.body", "Agents see its tools, and a call says what's missing until it's set.")}
        </Banner>
      )}
      {server.state === "off" && (
        <Banner tone="info" icon={Power} title={t("mcpServer.serverOff.title", "Off: agents don't see it")} quiet>
          {t("mcpServer.serverOff.body", "Its tools leave every agent's list, and nothing starts it. Turn it on from the menu, or on the AI page.")}
        </Banner>
      )}
      <Facts label={t("mcpServer.facts.label", "About {{name}}", { name: server.name })}>
        <Fact icon={Wrench} label={t("mcpServer.facts.tools", "Tools")}>
          {toolsLine(server)}
        </Fact>
        <Fact icon={Hash} label={t("mcpServer.facts.size", "Tool list size")}>
          {catalogSize(server) ?? <span className="subtle">{t("mcpServer.facts.sizeUnknown", "Known after its first start")}</span>}
        </Fact>
        <Fact icon={Activity} label={t("mcpServer.facts.calls", "Calls")}>
          {server.calls ? t("mcpServer.facts.callCount", { one: "{{count}} call", other: "{{count}} calls" }, { count: server.calls }) : <span className="subtle">{t("mcpServer.facts.noCalls", "None yet")}</span>}
        </Fact>
        <Fact icon={PackageOpen} label={t("mcpServer.facts.runs", "Runs")}>
          <span className="mono truncate fact-line" title={server.sourceLabel}>
            {server.sourceLabel}
          </span>
        </Fact>
        {server.sandbox && (
          <Fact icon={Cpu} label={t("mcpServer.facts.kernel", "Kernel")}>
            {server.sandbox.plain ? (
              <span title={server.sandbox.plain}>{t("mcpServer.facts.kernelShared", "Shared with {{engine}}", { engine: engineNames[server.sandbox.engine] })}</span>
            ) : (
              runtimeLabel(server.sandbox.isolation, server.sandbox.runtime)
            )}
          </Fact>
        )}
        <Fact icon={Timer} label={t("mcpServer.facts.idle", "Idle")}>
          {server.lastStartMs ? (
            <T
              id="mcpServer.facts.idleLastStart"
              message="{{idle}}{{#subtle}}. Its last start took {{seconds}} s{{/subtle}}"
              values={{
                idle: idleLine(server.idleMinutes),
                seconds: new Intl.NumberFormat(locale, { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(server.lastStartMs / 1000),
                subtle: (text) => <span className="subtle">{text}</span>,
              }}
            />
          ) : (
            idleLine(server.idleMinutes)
          )}
        </Fact>
      </Facts>
      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setTab(String(k))}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("mcpServer.tabs.label", "MCP server views")}>
            <Tab id="tools" className="tab">
              {server.toolsKnown ? t("mcpServer.tabs.toolsCount", "Tools ({{count}})", { count: server.toolsList.length }) : t("mcpServer.tabs.tools", "Tools")}
            </Tab>
            <Tab id="activity" className="tab">
              {t("mcpServer.tabs.record", "Flight Recorder")}
            </Tab>
            <Tab id="settings" className="tab">
              {t("mcpServer.tabs.settings", "Settings")}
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
