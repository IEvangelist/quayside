/**
 * MCP servers in the AI page's Agents area (Labs flag `mcp-gateway`, docs: mcp-gateway): each server
 * the gateway offers agents connected with `quayside mcp --gateway`, with its lamp, its tools, its
 * calls and the size of its tool list, and Add Server. Loaded only while the flag is on.
 */
import { useQueryClient } from "@tanstack/react-query";
import { KeyRound, LogIn, Plus, ServerCog } from "lucide-react";
import { lazy, Suspense, useEffect, useState } from "react";
import { Link } from "react-aria-components";
import { useSearchParams } from "react-router";
import { useActivity } from "../../lib/activity";
import type { EngineErrorPayload } from "../../lib/api";
import { formatCount } from "../../lib/format";
import { GATEWAY_KEY, gatewayApi, serverFacts, serverLamp, useGateway, type GatewayServer, type GatewayView } from "../../lib/gateway";
import { T, useT } from "../../lib/i18n";
import { Lamp } from "../status";
import { Banner, Button, IconButton, PlayIcon, SkeletonRows, StopIcon } from "../ui";
import { SwitchControl } from "../pageControls";

const AddServerDialog = lazy(() => import("./AddServerDialog"));

/** What a row says went wrong, and how loudly: a failed start, what it still needs, or its last error. */
function problemOf(s: GatewayServer): { text: string; tone: "danger" | "warn" } | null {
  if (s.state === "needsSecret" || s.state === "signIn") return s.detail ? { text: s.detail, tone: "warn" } : null;
  if (s.state === "failed") return s.detail ? { text: s.detail, tone: "danger" } : null;
  if (s.lastError && s.state !== "off") return { text: s.lastError.tool ? `${s.lastError.tool}: ${s.lastError.message}` : s.lastError.message, tone: "danger" };
  return null;
}

function ServerRow({ server: s }: { server: GatewayServer }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  const href = `/ai/mcp/${encodeURIComponent(s.id)}`;
  const act = async (work: () => Promise<unknown>, failed: string) => {
    setBusy(true);
    try {
      await work();
    } catch (e) {
      notify({ tone: "danger", title: failed, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: GATEWAY_KEY });
    }
  };
  const setEnabled = (enabled: boolean) => {
    client.setQueryData<GatewayView>(GATEWAY_KEY, (v) => (v ? { ...v, servers: v.servers.map((x) => (x.id === s.id ? { ...x, enabled } : x)) } : v));
    void act(
      () => gatewayApi.update(s.id, { enabled }),
      enabled ? t("gateway.servers.row.turnOnFailed", "Couldn't turn {{name}} on", { name: s.name }) : t("gateway.servers.row.turnOffFailed", "Couldn't turn {{name}} off", { name: s.name }),
    );
  };
  const problem = problemOf(s);
  return (
    <li className="mcp-server-row" data-state={s.state}>
      <Lamp spec={serverLamp(s)} />
      <div className="mcp-server-main">
        <p className="mcp-server-title">
          <Link className="mcp-server-name" href={href}>
            {s.title || s.name}
          </Link>
          <span className="mcp-server-toolset mono" translate="no" title={t("gateway.servers.row.toolset", "Agents call its tools as {{call}}", { call: `${s.name}.<tool>` })}>
            {s.name}
          </span>
          {s.remote ? (
            <span className="labs-chip stencil remote-chip">{t("gateway.servers.row.remote", "Remote")}</span>
          ) : (
            <span className="labs-chip stencil">{t("gateway.servers.row.sandbox", "Sandbox")}</span>
          )}
        </p>
        <p className="mcp-server-facts">
          <span translate="no">{s.publisher}</span>
          <span aria-hidden="true"> · </span>
          {serverFacts(s)}
        </p>
        {problem && (
          <p className="mcp-server-problem" data-tone={problem.tone}>
            {problem.text}
          </p>
        )}
      </div>
      <div className="mcp-server-actions">
        {s.state === "needsSecret" ? (
          <Link className="btn btn-sm" href={`${href}?tab=settings`}>
            <KeyRound size={14} aria-hidden="true" />
            <span className="btn-label">{t("gateway.servers.row.addSecret", "Add Secret")}</span>
          </Link>
        ) : s.state === "signIn" ? (
          <Button
            size="sm"
            icon={LogIn}
            isPending={busy}
            onPress={() => void act(() => gatewayApi.signIn(s.id), t("gateway.servers.row.signInFailed", "Couldn't sign in to {{name}}", { name: s.name }))}
          >
            {t("gateway.servers.row.signIn", "Sign In")}
          </Button>
        ) : s.state === "running" ? (
          <IconButton
            size="sm"
            icon={StopIcon}
            label={t("gateway.servers.row.stop", "Stop {{name}}", { name: s.name })}
            tooltip={t("gateway.servers.row.stopTooltip", "Stop")}
            isDisabled={busy}
            onPress={() => void act(() => gatewayApi.stop(s.id), t("gateway.servers.row.stopFailed", "Couldn't stop {{name}}", { name: s.name }))}
          />
        ) : (
          s.enabled && (
            <IconButton
              size="sm"
              icon={PlayIcon}
              label={t("gateway.servers.row.start", "Start {{name}} now", { name: s.name })}
              tooltip={s.toolsKnown ? t("gateway.servers.row.startTooltip", "Start now") : t("gateway.servers.row.startToRead", "Start now to read its tools")}
              isDisabled={busy || s.state === "starting"}
              onPress={() => void act(() => gatewayApi.start(s.id), t("gateway.servers.row.startFailed", "Couldn't start {{name}}", { name: s.name }))}
            />
          )
        )}
        <SwitchControl label={t("gateway.servers.row.offer", "Offer {{name}} to agents", { name: s.name })} isSelected={s.enabled} isDisabled={busy} onChange={setEnabled} />
      </div>
    </li>
  );
}

export default function McpServers() {
  const t = useT();
  const gateway = useGateway();
  const [adding, setAdding] = useState(false);
  const [params] = useSearchParams();
  const servers = gateway.data?.servers ?? [];
  // `?section=mcp-servers` (a server's page links back here) brings the list into view once it shows.
  const focus = params.get("section") === "mcp-servers";
  const ready = !gateway.isPending;
  useEffect(() => {
    if (!focus || !ready) return;
    const id = window.setTimeout(() => {
      const main = document.getElementById("main");
      const el = document.getElementById("ai-mcp-servers");
      if (main && el) main.scrollTo({ top: el.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - 16 });
    }, 250);
    return () => window.clearTimeout(id);
  }, [focus, ready]);
  return (
    <section className="ai-pane mcp-gateway" aria-labelledby="ai-mcp-servers">
      <div className="mcp-gateway-head">
        <h3 className="ai-pane-title" id="ai-mcp-servers">
          {t("gateway.servers.title", "MCP servers")}
          {servers.length > 0 && <span className="mcp-tools-count num"> {formatCount(servers.length)}</span>}
        </h3>
        <Button size="sm" variant={servers.length || gateway.isPending ? "default" : "primary"} icon={Plus} onPress={() => setAdding(true)}>
          {t("gateway.servers.add", "Add Server…")}
        </Button>
      </div>
      <p className="setting-hint">
        <T
          id="gateway.servers.hint"
          message="Servers from the MCP Registry, each in a sandbox of its own or reached remotely. Agents connected with {{command}} load each one as a toolset, and every tool is off, asks you first, or runs."
          // i18n-ignore: a command typed as it is
          values={{ command: <span className="mono">quayside mcp --gateway</span> }}
        />
      </p>
      {gateway.isPending ? (
        <SkeletonRows rows={2} label={t("gateway.servers.loading", "Loading MCP servers")} />
      ) : gateway.error ? (
        <Banner
          tone="danger"
          icon={ServerCog}
          title={t("gateway.servers.error", "Couldn't read the MCP servers")}
          actions={
            <Button size="sm" isPending={gateway.isRefetching} onPress={() => void gateway.refetch()}>
              {t("gateway.servers.retry", "Try Again")}
            </Button>
          }
        >
          {(gateway.error as unknown as EngineErrorPayload).message}
        </Banner>
      ) : servers.length === 0 ? (
        <p className="summary-empty mcp-gateway-empty">
          {t(
            "gateway.servers.empty",
            "No servers yet. Add one from the MCP Registry, such as GitHub or Playwright: Quayside shows what it can reach before anything runs, and starts it only when an agent first calls one of its tools.",
          )}
        </p>
      ) : (
        <ul className="mcp-servers" aria-label={t("gateway.servers.title", "MCP servers")}>
          {servers.map((s) => (
            <ServerRow key={s.id} server={s} />
          ))}
        </ul>
      )}
      {adding && (
        <Suspense fallback={null}>
          <AddServerDialog taken={servers.map((s) => s.name)} onClose={() => setAdding(false)} />
        </Suspense>
      )}
    </section>
  );
}
