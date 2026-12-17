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
import { Banner, Button, EmptyState, FormDialog, IconButton, SkeletonRows } from "../components/ui";
import { api, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatDateTime, formatRelative, pluralize } from "../lib/format";
import { summarizeNetwork } from "../lib/inspect";
import { useContainers, useInspect, useNetworks, useRemove } from "../lib/queries";
import { useUi } from "../lib/ui";

function ConnectDialog({ network, exclude, isOpen, onClose }: { network: string; exclude: Set<string>; isOpen: boolean; onClose: () => void }) {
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
      title={`Connect a Container to ${network}`}
      submitLabel="Connect"
      isPending={pending}
      onSubmit={async () => {
        if (!container) return false;
        setPending(true);
        try {
          await api.networkConnect(engine, network, String(container), alias.trim() || undefined);
          void queryClient.invalidateQueries({ queryKey: [engine, "networks", "members", network] });
          void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
          const name = choices.find((c) => c.id === container)?.name ?? "The container";
          notify({ tone: "ok", title: `Connected ${name} to ${network}` }, "success");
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
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't connect">
          {error.message}
        </Banner>
      )}
      {choices.length === 0 ? (
        <p className="muted" style={{ margin: 0 }}>
          Every container is already on this network.
        </p>
      ) : (
        <Select className="field" selectedKey={container} onSelectionChange={setContainer} placeholder="Choose a container…" autoFocus>
          <Label className="field-label">Container</Label>
          <AriaButton className="input select-trigger">
            <SelectValue>{({ selectedText, isPlaceholder }) => <span className={isPlaceholder ? "subtle" : undefined}>{isPlaceholder ? "Choose a container…" : selectedText}</span>}</SelectValue>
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
        <Label className="field-label">Alias</Label>
        <Input className="input mono" placeholder="Optional, like api…" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          Other containers on {network} can reach it by this name, as well as by its container name.
        </Text>
      </TextField>
    </FormDialog>
  );
}

export function NetworkDetailPage() {
  const { name: raw = "" } = useParams();
  const name = decodeURIComponent(raw);
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const networks = useNetworks();
  const inspect = useInspect("network", name);
  const remove = useRemove("network");
  const { confirm } = useUi();
  const { notify } = useActivity();
  const focus = useDetailFocus();
  const [connecting, setConnecting] = useState(false);
  const members = useQuery({ queryKey: [engine, "networks", "members", name], queryFn: () => api.networkMembers(engine, name), staleTime: 5_000 });
  const disconnect = useMutation({
    mutationFn: (m: { id: string; name: string }) => api.networkDisconnect(engine, name, m.id),
    onSuccess: (_, m) => {
      void queryClient.invalidateQueries({ queryKey: [engine, "networks", "members", name] });
      notify({ tone: "ok", title: `Disconnected ${m.name} from ${name}` }, "success");
    },
    onError: (e: EngineErrorPayload, m) => notify({ tone: "danger", title: `Couldn't disconnect ${m.name}`, description: e.message }, "failure"),
  });
  const summary = useMemo(() => (inspect.data ? summarizeNetwork(inspect.data) : null), [inspect.data]);
  const network = networks.data?.find((n) => n.name === name);
  const tab = params.get("tab") ?? "containers";

  if (networks.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label="Loading network" />
      </div>
    );
  }
  if (!network) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="This network no longer exists"
          actions={
            <Button variant="primary" onPress={() => navigate("/networks")}>
              Back to Networks
            </Button>
          }
        >
          It may have been removed from another window or the terminal.
        </EmptyState>
      </div>
    );
  }

  const list = members.data ?? [];
  const fixed = network.name === "host" || network.name === "none" || network.driver === "host" || network.driver === "null";
  const access = fixed ? (network.name === "none" ? "No network" : "Shares the host's network") : network.internal ? "Internal only" : "Internet access";
  const created = summary?.createdAt ? Date.parse(summary.createdAt) / 1000 : network.createdAt;

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/networks">Networks</Link>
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
              <span>{network.driver} driver</span>
              <MetaItem>{access}</MetaItem>
              <MetaItem>{members.isPending ? "Checking members…" : list.length ? pluralize(list.length, "container") : "No containers"}</MetaItem>
              {network.builtin && <MetaItem>Built in</MetaItem>}
            </>
          }
          actions={
            <>
              <IconButton
                icon={Trash}
                label={`Remove network ${name}`}
                tooltip={network.builtin ? "Built-in networks can't be removed" : "Remove network"}
                isDisabled={network.builtin}
                onPress={async () => {
                  const ok = await confirm({
                    title: `Remove network ${name}?`,
                    body: list.length ? `${pluralize(list.length, "container")} are still connected, so the engine will refuse. Disconnect them first.` : "Containers can't use this network once it's gone.",
                    confirmLabel: "Remove Network",
                  });
                  if (ok) remove.mutate({ id: name, name }, { onSuccess: () => navigate("/networks") });
                }}
              />
              <Button variant="primary" icon={Plug} isDisabled={fixed} onPress={() => setConnecting(true)}>
                Connect a Container…
              </Button>
            </>
          }
        />
        <Facts label={`About ${name}`}>
          <Fact icon={Route} label="Subnet" wide={(summary?.subnets.length ?? 0) > 1}>
            {summary?.subnets.length ? (
              summary.subnets.map((s) => (
                <span key={s.subnet} className="mono subnet">
                  <span>{s.subnet}</span>
                  {s.gateway && <span className="subnet-gateway">via {s.gateway}</span>}
                </span>
              ))
            ) : (
              <span className="subtle">{fixed ? "Not applicable" : "Not reported"}</span>
            )}
          </Fact>
          <Fact icon={network.internal ? Lock : Globe} label="Access">
            {access}
          </Fact>
          <Fact icon={NetworkIcon} label="IPv6">
            {network.ipv6 || summary?.ipv6 ? "Enabled" : "Off"}
          </Fact>
          <Fact icon={Route} label="Network ID" action={<CopyButton value={network.id} label="Copy network ID" />}>
            <span className="mono truncate fact-line">{network.id.slice(0, 12)}</span>
          </Fact>
          {created && (
            <Fact icon={Calendar} label="Created">
              <span title={formatDateTime(created)}>{formatRelative(created)}</span>
            </Fact>
          )}
        </Facts>
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="Network views">
            <Tab id="containers" className="tab">
              Containers{list.length ? ` (${list.length})` : ""}
            </Tab>
            <Tab id="inspect" className="tab">
              Inspect
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="containers" className="tab-panel">
          {members.error ? (
            <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't list the containers on this network">
              {members.error.message}
            </Banner>
          ) : members.isPending ? (
            <SkeletonRows rows={3} label="Loading members" />
          ) : list.length === 0 ? (
            <EmptyState
              title="No containers on this network"
              actions={
                !fixed && (
                  <Button icon={Plug} onPress={() => setConnecting(true)}>
                    Connect a Container…
                  </Button>
                )
              }
            >
              Containers on the same network reach each other by name.
            </EmptyState>
          ) : (
            <ul className="usedby">
              {list.map((m) => (
                <li key={m.id} className="usedby-item">
                  <Link className="usedby-row" href={`/containers/${encodeURIComponent(m.id)}`}>
                    <Lamp spec={{ tone: m.running ? "ok" : "idle", label: m.running ? "Running" : "Stopped", icon: NetworkIcon }} hideLabel size={12} />
                    <span className="usedby-name">{m.name}</span>
                    <span className="mono subtle">{m.ip ?? "No address while stopped"}</span>
                    {m.aliases.filter((a) => a !== m.name && !m.id.startsWith(a)).length > 0 && (
                      <span className="subtle">aka {m.aliases.filter((a) => a !== m.name && !m.id.startsWith(a)).join(", ")}</span>
                    )}
                  </Link>
                  {!fixed && (
                    <Button size="sm" variant="quiet" icon={Unplug} isPending={disconnect.isPending && disconnect.variables?.id === m.id} onPress={() => disconnect.mutate(m)}>
                      Disconnect
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          )}
        </TabPanel>
        <TabPanel id="inspect" className="tab-panel">
          {inspect.error ? (
            <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't load details">
              {inspect.error.message}
            </Banner>
          ) : inspect.data ? (
            <JsonView value={inspect.data} label={`Details for ${name} as JSON`} />
          ) : (
            <SkeletonRows rows={6} label="Loading details" />
          )}
        </TabPanel>
      </Tabs>
      <ConnectDialog network={name} exclude={new Set(list.map((m) => m.id))} isOpen={connecting} onClose={() => setConnecting(false)} />
    </div>
  );
}
