import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Calendar, ChevronDown, Globe, Lock, Network as NetworkIcon, Plug, Route, Trash, TriangleExclamationPoint, Unplug } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Breadcrumb, Breadcrumbs, Input, Label, Link, ListBox, ListBoxItem, Popover, Select, SelectValue, Tab, TabList, TabPanel, Tabs, Text, TextField, Button as AriaButton, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { JsonView } from "../components/Inspect";
import { Lamp } from "../components/status";
import { Banner, Button, EmptyState, IconButton, SkeletonRows } from "../components/ui";
import { FormDialog } from "../components/pageControls";
import { api, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatDateTime, formatRelative } from "../lib/format";
import { useT } from "../lib/i18n";
import { summarizeNetwork } from "../lib/inspect";
import { useContainers, useNetworks, useRemove } from "../lib/queries";
import { useInspect } from "../lib/detailQueries";
import { useUi } from "../lib/ui";
import { OriginNote, clusterWarning } from "../components/ResourceOrigin";
import { networkOrigin } from "../lib/leftovers";

function ConnectDialog({ network, exclude, isOpen, onClose }: { network: string; exclude: Set<string>; isOpen: boolean; onClose: () => void }) {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const containers = useContainers();
  const choices = (containers.data ?? []).filter((c) => !exclude.has(c.id));
  const [container, setContainer] = useState<Key | null>(null);
  const [alias, setAlias] = useState("");
  const [error, setError] = useState<EngineErrorPayload | null>(null);
  const [pending, setPending] = useState(false);
  useEffect(() => {
    if (!isOpen) return;
    setContainer(null);
    setAlias("");
    setError(null);
  }, [isOpen]);
  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(o) => !o && !pending && onClose()}
      title={t("networkDetail.connect.title", "Connect a Container to {{network}}", { network })}
      submitLabel={t("networkDetail.connect.submit", "Connect")}
      isPending={pending}
      onSubmit={async () => {
        if (!container) return false;
        setPending(true);
        try {
          await api.networkConnect(engine, network, String(container), alias.trim() || undefined);
          void queryClient.invalidateQueries({ queryKey: [engine, "networks", "members", network] });
          void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
          const name = choices.find((c) => c.id === container)?.name;
          const title =
            name != null
              ? t("networkDetail.connect.done", "Connected {{name}} to {{network}}", { name, network })
              : t("networkDetail.connect.doneUnnamed", "Connected the container to {{network}}", { network });
          notify({ tone: "ok", title }, "success");
          onClose();
          return true;
        } catch (e) {
          setError(e as EngineErrorPayload);
          return false;
        } finally {
          setPending(false);
        }
      }}
    >
      {error && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("networkDetail.connect.error", "Couldn't connect")}>
          {error.message}
        </Banner>
      )}
      {choices.length === 0 ? (
        <p className="muted" style={{ margin: 0 }}>
          {t("networkDetail.connect.none", "Every container is already on this network.")}
        </p>
      ) : (
        <Select className="field" selectedKey={container} onSelectionChange={setContainer} placeholder={t("networkDetail.connect.placeholder", "Choose a container…")} autoFocus>
          <Label className="field-label">{t("networkDetail.connect.container", "Container")}</Label>
          <AriaButton className="input select-trigger">
            <SelectValue>
              {({ selectedText, isPlaceholder }) => (
                <span className={isPlaceholder ? "subtle" : undefined}>{isPlaceholder ? t("networkDetail.connect.placeholder", "Choose a container…") : selectedText}</span>
              )}
            </SelectValue>
            <ChevronDown size={14} aria-hidden="true" className="subtle" />
          </AriaButton>
          <Popover className="popover" placement="bottom start">
            <ListBox className="menu" items={choices}>
              {(c) => (
                <ListBoxItem id={c.id} className="menu-item" textValue={c.name}>
                  <Lamp spec={{ tone: c.state === "running" ? "ok" : "idle", label: c.state, icon: NetworkIcon }} hideLabel size={12} />
                  <span className="menu-item-label">{c.name}</span>
                  <span className="menu-item-hint mono">{c.image}</span>
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
        </Select>
      )}
      <TextField className="field" value={alias} onChange={setAlias} name="network-alias">
        <Label className="field-label">{t("networkDetail.connect.alias", "Alias")}</Label>
        <Input className="input mono" placeholder={t("networkDetail.connect.aliasPlaceholder", "Optional, like api…")} spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {t("networkDetail.connect.aliasDescription", "Other containers on {{network}} can reach it by this name, as well as by its container name.", { network })}
        </Text>
      </TextField>
    </FormDialog>
  );
}

export function NetworkDetailPage() {
  const t = useT();
  const { name: raw = "" } = useParams();
  const name = decodeURIComponent(raw);
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const networks = useNetworks();
  const containers = useContainers();
  const inspect = useInspect("network", name);
  const remove = useRemove("network");
  const { confirm } = useUi();
  const { notify } = useActivity();
  const focus = useDetailFocus("containers");
  const [connecting, setConnecting] = useState(false);
  const members = useQuery({ queryKey: [engine, "networks", "members", name], queryFn: () => api.networkMembers(engine, name), staleTime: 5_000 });
  const disconnect = useMutation({
    mutationFn: (m: { id: string; name: string }) => api.networkDisconnect(engine, name, m.id),
    onSuccess: (_, m) => {
      void queryClient.invalidateQueries({ queryKey: [engine, "networks", "members", name] });
      notify({ tone: "ok", title: t("networkDetail.disconnect.done", "Disconnected {{name}} from {{network}}", { name: m.name, network: name }) }, "success");
    },
    onError: (e: EngineErrorPayload, m) =>
      notify({ tone: "danger", title: t("networkDetail.disconnect.error", "Couldn't disconnect {{name}}", { name: m.name }), description: e.message }, "failure"),
  });
  const summary = useMemo(() => (inspect.data ? summarizeNetwork(inspect.data) : null), [inspect.data]);
  const network = networks.data?.find((n) => n.name === name);
  const tab = params.get("tab") ?? "containers";

  if (networks.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label={t("networkDetail.loading", "Loading network")} />
      </div>
    );
  }
  if (!network) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("networkDetail.missing.title", "This network no longer exists")}
          actions={
            <Button variant="primary" onPress={() => navigate("/networks")}>
              {t("networkDetail.missing.back", "Back to Networks")}
            </Button>
          }
        >
          {t("networkDetail.missing.body", "It may have been removed from another window or the terminal.")}
        </EmptyState>
      </div>
    );
  }

  const list = members.data ?? [];
  const origin = networkOrigin(network, containers.data ?? []);
  const fixed = network.name === "host" || network.name === "none" || network.driver === "host" || network.driver === "null";
  const access = fixed
    ? network.name === "none"
      ? t("networkDetail.access.none", "No network")
      : t("networkDetail.access.host", "Shares the host's network")
    : network.internal
      ? t("networkDetail.access.internal", "Internal only")
      : t("networkDetail.access.internet", "Internet access");
  const created = summary?.createdAt ? Date.parse(summary.createdAt) / 1000 : network.createdAt;
  // The catalog's scanner reads an `action` prop as code and doesn't extract a t() inside one, so this is translated here.
  const copyIdLabel = t("networkDetail.facts.copyId", "Copy network ID");

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/networks">{t("networkDetail.breadcrumb", "Networks")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={name}
          status={
            <>
              <span>{t("networkDetail.status.driver", "{{driver}} driver", { driver: network.driver })}</span>
              <MetaItem>{access}</MetaItem>
              <MetaItem>
                {members.isPending
                  ? t("networkDetail.status.checking", "Checking members…")
                  : t("networkDetail.status.members", { "=0": "No containers", one: "{{count}} container", other: "{{count}} containers" }, { count: list.length })}
              </MetaItem>
              {network.builtin && <MetaItem>{t("networkDetail.status.builtIn", "Built-in")}</MetaItem>}
              {(origin.kind === "app" || origin.kind === "cluster") && (
                <MetaItem>
                  <OriginNote origin={origin} noun="network" />
                </MetaItem>
              )}
            </>
          }
          actions={
            <>
              <IconButton
                icon={Trash}
                label={t("networkDetail.remove.label", "Remove network {{name}}", { name })}
                tooltip={network.builtin ? t("networkDetail.remove.builtIn", "Built-in networks can't be removed") : t("networkDetail.remove.tooltip", "Remove network")}
                isDisabled={network.builtin}
                onPress={async () => {
                  const ok = await confirm({
                    title: t("networkDetail.remove.title", "Remove network {{name}}?", { name }),
                    body: (
                      <>
                        {network.cluster && <p>{clusterWarning("network", t)}</p>}
                        <p>
                          {list.length
                            ? t(
                                "networkDetail.remove.bodyConnected",
                                {
                                  one: "{{count}} container is still connected, so the engine will refuse. Disconnect it first.",
                                  other: "{{count}} containers are still connected, so the engine will refuse. Disconnect them first.",
                                },
                                { count: list.length },
                              )
                            : t("networkDetail.remove.body", "Containers can't use this network once it's gone.")}
                        </p>
                      </>
                    ),
                    confirmLabel: t("networkDetail.remove.confirm", "Remove Network"),
                  });
                  if (ok) remove.mutate({ id: name, name }, { onSuccess: () => navigate("/networks") });
                }}
              />
              <Button variant="primary" icon={Plug} isDisabled={fixed} onPress={() => setConnecting(true)}>
                {t("networkDetail.connect.label", "Connect a Container…")}
              </Button>
            </>
          }
        />
        <Facts fold label={t("networkDetail.facts.label", "About {{name}}", { name })}>
          <Fact icon={Route} label={t("networkDetail.facts.subnet", "Subnet")} wide={(summary?.subnets.length ?? 0) > 1}>
            {summary?.subnets.length ? (
              summary.subnets.map((s) => (
                <span key={s.subnet} className="mono subnet">
                  <span>{s.subnet}</span>
                  {s.gateway && <span className="subnet-gateway">{t("networkDetail.facts.gateway", "via {{gateway}}", { gateway: s.gateway })}</span>}
                </span>
              ))
            ) : (
              <span className="subtle">{fixed ? t("networkDetail.facts.notApplicable", "Not applicable") : t("networkDetail.facts.notReported", "Not reported")}</span>
            )}
          </Fact>
          <Fact icon={network.internal ? Lock : Globe} label={t("networkDetail.facts.access", "Access")}>
            {access}
          </Fact>
          {/* i18n-ignore: a protocol name */}
          <Fact icon={NetworkIcon} label="IPv6">
            {network.ipv6 || summary?.ipv6 ? t("networkDetail.facts.ipv6Enabled", "Enabled") : t("networkDetail.facts.ipv6Off", "Off")}
          </Fact>
          <Fact icon={Route} label={t("networkDetail.facts.id", "Network ID")} action={<CopyButton value={network.id} label={copyIdLabel} />}>
            <span className="mono truncate fact-line">{network.id.slice(0, 12)}</span>
          </Fact>
          {created && (
            <Fact icon={Calendar} label={t("networkDetail.facts.created", "Created")}>
              <span title={formatDateTime(created)}>{formatRelative(created)}</span>
            </Fact>
          )}
        </Facts>
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("networkDetail.tabs.label", "Network views")}>
            <Tab id="containers" className="tab">
              {list.length ? t("networkDetail.tabs.containersCount", "Containers ({{count}})", { count: list.length }) : t("networkDetail.tabs.containers", "Containers")}
            </Tab>
            <Tab id="inspect" className="tab">
              {t("networkDetail.tabs.inspect", "Inspect")}
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="containers" className="tab-panel">
          {members.error ? (
            <Banner tone="danger" icon={TriangleExclamationPoint} title={t("networkDetail.members.error", "Couldn't list the containers on this network")}>
              {members.error.message}
            </Banner>
          ) : members.isPending ? (
            <SkeletonRows rows={3} label={t("networkDetail.members.loading", "Loading members")} />
          ) : list.length === 0 ? (
            <EmptyState
              title={t("networkDetail.members.empty.title", "No containers on this network")}
              actions={
                !fixed && (
                  <Button icon={Plug} onPress={() => setConnecting(true)}>
                    {t("networkDetail.connect.label", "Connect a Container…")}
                  </Button>
                )
              }
            >
              {t("networkDetail.members.empty.body", "Containers on the same network reach each other by name.")}
            </EmptyState>
          ) : (
            <ul className="usedby">
              {list.map((m) => (
                <li key={m.id} className="usedby-item">
                  <Link className="usedby-row" href={`/containers/${encodeURIComponent(m.id)}`}>
                    <Lamp
                      spec={{ tone: m.running ? "ok" : "idle", label: m.running ? t("networkDetail.members.running", "Running") : t("networkDetail.members.stopped", "Stopped"), icon: NetworkIcon }}
                      hideLabel
                      size={12}
                    />
                    <span className="usedby-name">{m.name}</span>
                    <span className="mono subtle">{m.ip ?? t("networkDetail.members.noAddress", "No address while stopped")}</span>
                    {m.aliases.filter((a) => a !== m.name && !m.id.startsWith(a)).length > 0 && (
                      <span className="subtle">
                        {t("networkDetail.members.aliases", "aka {{aliases}}", { aliases: m.aliases.filter((a) => a !== m.name && !m.id.startsWith(a)).join(", ") })}
                      </span>
                    )}
                  </Link>
                  {!fixed && (
                    <Button size="sm" variant="quiet" icon={Unplug} isPending={disconnect.isPending && disconnect.variables?.id === m.id} onPress={() => disconnect.mutate(m)}>
                      {t("networkDetail.disconnect.label", "Disconnect")}
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          )}
        </TabPanel>
        <TabPanel id="inspect" className="tab-panel">
          {inspect.error ? (
            <Banner tone="danger" icon={TriangleExclamationPoint} title={t("networkDetail.inspect.error", "Couldn't load details")}>
              {inspect.error.message}
            </Banner>
          ) : inspect.data ? (
            <JsonView value={inspect.data} label={t("networkDetail.inspect.label", "Details for {{name}} as JSON", { name })} />
          ) : (
            <SkeletonRows rows={6} label={t("networkDetail.inspect.loading", "Loading details")} />
          )}
        </TabPanel>
      </Tabs>
      <ConnectDialog network={name} exclude={new Set(list.map((m) => m.id))} isOpen={connecting} onClose={() => setConnecting(false)} />
    </div>
  );
}
