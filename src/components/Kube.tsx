import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { ChevronDown, FileUp, FolderUp, ShieldAlert, ShipWheel, TriangleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Label, ListBox, ListBoxItem, Popover, Select, SelectValue, type Key } from "react-aria-components";
import { useNavigate } from "react-router";
import type { KubeApps, KubeStatus } from "../lib/api";
import { useT } from "../lib/i18n";
import { KUBE_STATUS_KEY, kubeApi, useKubeJob, useKubeSelect, useKubeStatus } from "../lib/kube";
import { reachOf, reachText, serverOf } from "../lib/kubeRecovery";
import { Banner, Button } from "./ui";
import { KubeSetup } from "./KubeCluster";

const ALL = "*";
const NONE = "";
// i18n-ignore: a product name, the same in every language
const KUBERNETES = "Kubernetes";

/** What's missing for Kubernetes, and a click to fix each where Quayside can. */
function NotSetUp({ status, onRecheck, checking }: { status: KubeStatus; onRecheck: () => void; checking: boolean }) {
  const t = useT();
  return (
    <div className="kube-setup">
      <Heading slot="title" className="kube-title">
        {t("kubePanel.setup.title", "Set up Kubernetes")}
      </Heading>
      <KubeSetup status={status} checking={checking} onRecheck={onRecheck} />
    </div>
  );
}

function ContextPicker({ status, onDone }: { status: KubeStatus; onDone: () => void }) {
  const t = useT();
  const select = useKubeSelect();
  const kubeJob = useKubeJob();
  const context = status.context;
  const namespaces = useQuery({ queryKey: ["kube", "namespaces", context], queryFn: () => kubeApi.namespaces(context!), enabled: !!context, staleTime: 30_000, retry: false });
  const contextDefault = (name: string | null) => status.contexts.find((c) => c.name === name)?.namespace ?? "default";
  const listed = namespaces.data ?? [];
  const nsItems = [{ id: ALL, label: t("kubePanel.namespace.all", "All namespaces") }, ...[...new Set([...listed, ...(status.namespace ? [status.namespace] : []), ...(context ? [contextDefault(context)] : [])])].sort().map((n) => ({ id: n, label: n }))];
  const contextItems = [...status.contexts.map((c) => ({ id: c.name, label: c.name, hint: c.server ?? c.cluster ?? "" })), { id: NONE, label: t("kubePanel.context.none", "Don't show Kubernetes apps"), hint: "" }];

  const apply = async (directory: boolean) => {
    if (!context) return;
    const picked = await open(
      directory
        ? { title: t("kubePanel.apply.folderTitle", "Apply a folder of manifests"), directory: true }
        : { title: t("kubePanel.apply.fileTitle", "Apply a manifest"), filters: [{ name: t("kubePanel.apply.filter", "Kubernetes manifest"), extensions: ["yaml", "yml", "json"] }] },
    );
    if (typeof picked !== "string") return;
    onDone();
    const name = picked.split(/[\\/]/).pop() ?? picked;
    kubeJob(context, { action: "apply", path: picked, namespace: status.namespace }, t("kubePanel.apply.task", "Apply {{name}}", { name }), t("kubePanel.apply.done", "Applied {{name}}", { name }));
  };

  return (
    <div className="kube-picker">
      <Heading slot="title" className="kube-title">
        {KUBERNETES}
      </Heading>
      <p className="subtle">{t("kubePanel.picker.hint", "Apps in a kubectl context show here beside Compose apps.")}</p>
      <Select
        className="field"
        selectedKey={context ?? NONE}
        onSelectionChange={(k: Key | null) => {
          if (k == null) return;
          const next = String(k) || null;
          void select(next, next ? contextDefault(next) : null);
        }}
      >
        <Label className="field-label">{t("kubePanel.context.label", "Context")}</Label>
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
          <Label className="field-label">{t("kubePanel.namespace.label", "Namespace")}</Label>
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
      {namespaces.error && <p className="subtle kube-note">{t("kubePanel.namespace.failed", "Quayside can't list namespaces: {{error}}", { error: namespaces.error.message })}</p>}
      {context && !status.namespace && <p className="subtle kube-note">{t("kubePanel.namespace.allHint", "Every namespace but the cluster's own (kube-system and the like).")}</p>}
      {context && (
        <div className="kube-actions">
          <Button size="sm" icon={FileUp} onPress={() => void apply(false)}>
            {t("kubePanel.apply.manifest", "Apply Manifest…")}
          </Button>
          <Button size="sm" icon={FolderUp} onPress={() => void apply(true)}>
            {t("kubePanel.apply.folder", "Apply Folder…")}
          </Button>
        </div>
      )}
      {status.kubectl && (
        <p className="subtle kube-note mono truncate" title={status.kubectl} translate="no">
          {/* i18n-ignore: the tool's name, its version and its path */}
          kubectl {status.version ?? ""} · {status.kubectl}
        </p>
      )}
    </div>
  );
}

/** The Apps page's Kubernetes control: which context and namespace it shows, or why it can't. */
export function KubeControls() {
  const t = useT();
  const status = useKubeStatus();
  const queryClient = useQueryClient();
  const [isOpen, setOpen] = useState(false);
  const s = status.data;
  if (!s) return null;
  const label = s.problem ? KUBERNETES : s.context ? (s.namespace != null ? `${s.context} · ${s.namespace}` : t("kubePanel.trigger.allNamespaces", "{{context}} · all namespaces", { context: s.context })) : KUBERNETES;
  return (
    <DialogTrigger isOpen={isOpen} onOpenChange={setOpen}>
      <Button variant="quiet" icon={ShipWheel} className="kube-trigger">
        <span className="truncate" translate={s.context ? "no" : undefined}>
          {label}
        </span>
      </Button>
      <Popover className="popover kube-popover" placement="bottom end" offset={6}>
        <Dialog className="kube-dialog" aria-label={KUBERNETES}>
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

/** What kept Kubernetes apps from listing: why the cluster can't be reached, the cluster's error, or RBAC denials as the API server said them. */
export function KubeNotices({ apps, error, context }: { apps: KubeApps | undefined; error: { message: string } | null; context: string | null }) {
  const t = useT();
  const status = useKubeStatus().data;
  const navigate = useNavigate();
  if (error) {
    const title =
      context != null ? t("kubePanel.notices.failed", "Quayside can't list Kubernetes apps in {{context}}", { context }) : t("kubePanel.notices.failedHere", "Quayside can't list Kubernetes apps in this context");
    const reach = reachOf(error);
    if (reach && context != null) {
      const text = reachText(t, reach, context, serverOf(status, context));
      return (
        <Banner
          tone="warn"
          icon={TriangleExclamationPoint}
          title={title}
          actions={
            <Button size="sm" icon={ShipWheel} onPress={() => navigate("/kubernetes")}>
              {t("kubePanel.notices.open", "Open Kubernetes")}
            </Button>
          }
        >
          <p className="kube-notice-reach">{text.title}</p>
          <p>{text.body}</p>
        </Banner>
      );
    }
    return (
      <Banner tone="warn" icon={TriangleExclamationPoint} title={title}>
        {error.message}
      </Banner>
    );
  }
  if (!apps || apps.warnings.length === 0) return null;
  return (
    <Banner
      tone="warn"
      icon={ShieldAlert}
      title={t(
        "kubePanel.notices.denied",
        { one: "This account can't list {{count}} kind of object in {{context}}", other: "This account can't list {{count}} kinds of object in {{context}}" },
        { count: apps.warnings.length, context: apps.context },
      )}
    >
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
