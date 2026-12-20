import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { ChevronDown, FileUp, FolderUp, RefreshCw, ShieldAlert, ShipWheel, TriangleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Label, ListBox, ListBoxItem, Popover, Select, SelectValue, type Key } from "react-aria-components";
import type { KubeApps, KubeStatus } from "../lib/api";
import { KUBE_STATUS_KEY, kubeApi, useKubeJob, useKubeSelect, useKubeStatus } from "../lib/kube";
import { pluralize } from "../lib/format";
import { Banner, Button } from "./ui";

const ALL = "*";
const NONE = "";

/** The setup sentence and how to fix it, when kubectl or a context is missing. */
function NotSetUp({ status, onRecheck, checking }: { status: KubeStatus; onRecheck: () => void; checking: boolean }) {
  return (
    <div className="kube-setup">
      <Heading slot="title" className="kube-title">
        Kubernetes isn't set up
      </Heading>
      <p className="muted">{status.problem}</p>
      <p className="subtle">Quayside uses kubectl from PATH and never changes your kubeconfig. Once a context works in a terminal, it works here.</p>
      <div className="kube-actions">
        <Button size="sm" icon={RefreshCw} isPending={checking} onPress={onRecheck}>
          Check Again
        </Button>
      </div>
    </div>
  );
}

function ContextPicker({ status, onDone }: { status: KubeStatus; onDone: () => void }) {
  const select = useKubeSelect();
  const kubeJob = useKubeJob();
  const context = status.context;
  const namespaces = useQuery({ queryKey: ["kube", "namespaces", context], queryFn: () => kubeApi.namespaces(context!), enabled: !!context, staleTime: 30_000, retry: false });
  const contextDefault = (name: string | null) => status.contexts.find((c) => c.name === name)?.namespace ?? "default";
  const listed = namespaces.data ?? [];
  const nsItems = [{ id: ALL, label: "All namespaces" }, ...[...new Set([...listed, ...(status.namespace ? [status.namespace] : []), ...(context ? [contextDefault(context)] : [])])].sort().map((n) => ({ id: n, label: n }))];
  const contextItems = [...status.contexts.map((c) => ({ id: c.name, label: c.name, hint: c.server ?? c.cluster ?? "" })), { id: NONE, label: "Don't show Kubernetes apps", hint: "" }];

  const apply = async (directory: boolean) => {
    if (!context) return;
    const picked = await open(
      directory ? { title: "Apply a folder of manifests", directory: true } : { title: "Apply a manifest", filters: [{ name: "Kubernetes manifest", extensions: ["yaml", "yml", "json"] }] },
    );
    if (typeof picked !== "string") return;
    onDone();
    const name = picked.split(/[\\/]/).pop() ?? picked;
    kubeJob(context, { action: "apply", path: picked, namespace: status.namespace }, `Apply ${name}`, `Applied ${name}`);
  };

  return (
    <div className="kube-picker">
      <Heading slot="title" className="kube-title">
        Kubernetes
      </Heading>
      <p className="subtle">Apps in a kubectl context show here beside Compose apps.</p>
      <Select
        className="field"
        selectedKey={context ?? NONE}
        onSelectionChange={(k: Key | null) => {
          if (k == null) return;
          const next = String(k) || null;
          void select(next, next ? contextDefault(next) : null);
        }}
      >
        <Label className="field-label">Context</Label>
        <AriaButton className="input select-trigger">
          <SelectValue>{({ selectedText }) => <span className="truncate">{selectedText}</span>}</SelectValue>
          <ChevronDown size={14} aria-hidden="true" className="subtle" />
        </AriaButton>
        <Popover className="popover" placement="bottom start">
          <ListBox className="menu" items={contextItems}>
            {(c) => (
              <ListBoxItem id={c.id} className="menu-item" textValue={c.label}>
                <span className="menu-item-label mono" translate="no">
                  {c.label}
                </span>
                {c.hint && <span className="menu-item-hint mono">{c.hint}</span>}
              </ListBoxItem>
            )}
          </ListBox>
        </Popover>
      </Select>
      {context && (
        <Select className="field" selectedKey={status.namespace ?? ALL} onSelectionChange={(k: Key | null) => k != null && void select(context, k === ALL ? null : String(k))}>
          <Label className="field-label">Namespace</Label>
          <AriaButton className="input select-trigger">
            <SelectValue>{({ selectedText }) => <span className="truncate">{selectedText}</span>}</SelectValue>
            <ChevronDown size={14} aria-hidden="true" className="subtle" />
          </AriaButton>
          <Popover className="popover" placement="bottom start">
            <ListBox className="menu" items={nsItems}>
              {(n) => (
                <ListBoxItem id={n.id} className="menu-item" textValue={n.label}>
                  <span className={n.id === ALL ? "menu-item-label" : "menu-item-label mono"} translate={n.id === ALL ? undefined : "no"}>
                    {n.label}
                  </span>
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
        </Select>
      )}
      {namespaces.error && <p className="subtle kube-note">Quayside can't list namespaces: {namespaces.error.message}</p>}
      {context && !status.namespace && <p className="subtle kube-note">Every namespace but the cluster's own (kube-system and the like).</p>}
      {context && (
        <div className="kube-actions">
          <Button size="sm" icon={FileUp} onPress={() => void apply(false)}>
            Apply Manifest…
          </Button>
          <Button size="sm" icon={FolderUp} onPress={() => void apply(true)}>
            Apply Folder…
          </Button>
        </div>
      )}
      {status.kubectl && (
        <p className="subtle kube-note mono truncate" title={status.kubectl} translate="no">
          kubectl {status.version ?? ""} · {status.kubectl}
        </p>
      )}
    </div>
  );
}

/** The Apps page's Kubernetes control: which context and namespace it shows, or why it can't. */
export function KubeControls() {
  const status = useKubeStatus();
  const queryClient = useQueryClient();
  const [isOpen, setOpen] = useState(false);
  const s = status.data;
  if (!s) return null;
  const label = s.problem ? "Kubernetes" : s.context ? `${s.context} · ${s.namespace ?? "all namespaces"}` : "Kubernetes";
  return (
    <DialogTrigger isOpen={isOpen} onOpenChange={setOpen}>
      <Button variant="quiet" icon={ShipWheel} className="kube-trigger">
        <span className="truncate" translate={s.context ? "no" : undefined}>
          {label}
        </span>
      </Button>
      <Popover className="popover kube-popover" placement="bottom end" offset={6}>
        <Dialog className="kube-dialog" aria-label="Kubernetes">
          {s.problem ? (
            <NotSetUp status={s} checking={status.isFetching} onRecheck={() => void queryClient.invalidateQueries({ queryKey: KUBE_STATUS_KEY })} />
          ) : (
            <ContextPicker status={s} onDone={() => setOpen(false)} />
          )}
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}

/** What kept Kubernetes apps from listing: the cluster's error, or RBAC denials as the API server said them. */
export function KubeNotices({ apps, error, context }: { apps: KubeApps | undefined; error: { message: string } | null; context: string | null }) {
  if (error) {
    return (
      <Banner tone="warn" icon={TriangleExclamationPoint} title={`Quayside can't list Kubernetes apps in ${context ?? "this context"}`}>
        {error.message}
      </Banner>
    );
  }
  if (!apps || apps.warnings.length === 0) return null;
  return (
    <Banner tone="warn" icon={ShieldAlert} title={`This account can't list ${pluralize(apps.warnings.length, "kind")} of object in ${apps.context}`}>
      <ul className="app-warnings">
        {apps.warnings.map((w) => (
          <li key={w} className="mono" translate="no">
            {w}
          </li>
        ))}
      </ul>
    </Banner>
  );
}
