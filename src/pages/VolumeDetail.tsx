import { useQuery } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Bookmark, Boxes, Calendar, Copy, Download, FolderInput, HardDrive, Trash, TriangleExclamationPoint, Upload } from "lucide-react";
import { useEffect, useState } from "react";
import { Breadcrumb, Breadcrumbs, FieldError, Input, Label, Link, Tab, TabList, TabPanel, Tabs, Text, TextField, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { FileBrowser } from "../components/Files";
import { JsonView } from "../components/Inspect";
import { BackupsTab, SavePointsTab } from "../components/SavePoints";
import { Lamp } from "../components/status";
import { Banner, Button, EmptyState, IconButton, SkeletonRows } from "../components/ui";
import { ButtonGroup, FormDialog } from "../components/pageControls";
import { api } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatDateTime, formatRelative } from "../lib/format";
import { T, useT } from "../lib/i18n";
import { useRemove, useVolumes, useContainers } from "../lib/queries";
import { useInspect } from "../lib/detailQueries";
import { useSavePoints } from "../lib/savepoints";
import { useUi } from "../lib/ui";
import { OriginNote, clusterWarning } from "../components/ResourceOrigin";
import { shortVolumeName, volumeOrigin } from "../lib/leftovers";

const namePattern = /^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/;

function CloneDialog({ source, onClose }: { source: string | null; onClose: () => void }) {
  const t = useT();
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();
  const volumes = useVolumes();
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setName(source ? `${source}-copy` : "");
    setError(null);
  }, [source]);
  return (
    <FormDialog
      isOpen={source !== null}
      onOpenChange={(o) => !o && onClose()}
      title={t("volumeDetail.clone.title", "Clone a Volume")}
      submitLabel={t("volumeDetail.clone.submit", "Clone")}
      onSubmit={() => {
        const v = name.trim();
        const problem = !v
          ? t("volumeDetail.clone.nameRequired", "Enter a name for the new volume.")
          : !namePattern.test(v)
            ? t("volumeDetail.clone.nameInvalid", "Start with a letter or number, then use letters, numbers, _ . or -.")
            : (volumes.data ?? []).some((x) => x.name === v)
              ? t("volumeDetail.clone.nameTaken", "A volume named {{name}} already exists.", { name: v })
              : null;
        setError(problem);
        if (problem || !source) return false;
        runTask(
          engine,
          t("volumeDetail.clone.task", "Clone {{source}} to {{target}}", { source, target: v }),
          (id, onOutput) => api.volumeJob(engine, { op: "clone", volume: source, target: v }, id, onOutput),
          {
            title: t("volumeDetail.clone.done", "Cloned {{source}} to {{target}}", { source, target: v }),
            action: { label: t("volumeDetail.clone.view", "View Volume"), href: `/volumes/${encodeURIComponent(v)}` },
            invalidate: ["volumes"],
          },
        );
        setActivityOpen(true);
        return true;
      }}
    >
      <p className="muted" style={{ margin: 0 }}>
        <T
          id="volumeDetail.clone.body"
          message="Copies everything in {{source}} into a new volume, keeping owners and permissions."
          values={{ source: <span className="mono">{source}</span> }}
        />
      </p>
      <TextField className="field" value={name} onChange={(v) => (setName(v), setError(null))} isInvalid={!!error} autoFocus name="clone-name">
        <Label className="field-label">{t("volumeDetail.clone.nameLabel", "New volume name")}</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {t("volumeDetail.clone.description", "Containers using {{source}} keep using it; point them at the copy when you're ready.", { source: source ?? "" })}
        </Text>
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
    </FormDialog>
  );
}

export function VolumeDetailPage() {
  const t = useT();
  const { name: raw = "" } = useParams();
  const name = decodeURIComponent(raw);
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const engine = useActiveKind();
  const volumes = useVolumes();
  const inspect = useInspect("volume", name);
  const remove = useRemove("volume");
  const { runTask } = useActivity();
  const { confirm, setActivityOpen } = useUi();
  const focus = useDetailFocus("files");
  const [cloning, setCloning] = useState<string | null>(null);
  const [taking, setTaking] = useState(false);
  const users = useQuery({ queryKey: [engine, "volumes", "users", name], queryFn: () => api.volumeUsers(engine, name), staleTime: 5_000 });
  const containers = useContainers();
  const saved = useSavePoints(engine);
  const savedHere = (saved.data?.savePoints ?? []).filter((p) => p.volume === name).length;
  const volume = volumes.data?.find((v) => v.name === name);
  const tab = params.get("tab") ?? "files";
  // The Volumes list's row menu opens the take dialog here with ?do=take.
  const doing = params.get("do");
  useEffect(() => {
    if (doing !== "take") return;
    setTaking(true);
    setParams((p) => (p.delete("do"), p), { replace: true });
  }, [doing, setParams]);

  if (volumes.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label={t("volumeDetail.loading", "Loading volume")} />
      </div>
    );
  }
  if (!volume) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("volumeDetail.missing.title", "This volume no longer exists")}
          actions={
            <Button variant="primary" onPress={() => navigate("/volumes")}>
              {t("volumeDetail.missing.back", "Back to Volumes")}
            </Button>
          }
        >
          {t("volumeDetail.missing.body", "It may have been removed from another window or the terminal.")}
        </EmptyState>
      </div>
    );
  }

  const inUse = users.data ?? [];
  const origin = volumeOrigin(volume, containers.data ?? [], { [name]: inUse });
  const shown = shortVolumeName(name);
  const exportVolume = async () => {
    const path = await save({
      title: t("volumeDetail.export.dialogTitle", "Export {{name}}", { name }),
      defaultPath: `${name}.tar`,
      filters: [{ name: t("volumeDetail.tarArchive", "Tar archive"), extensions: ["tar"] }],
    });
    if (!path) return;
    runTask(engine, t("volumeDetail.export.task", "Export {{name}}", { name }), (id, onOutput) => api.volumeJob(engine, { op: "export", volume: name, path }, id, onOutput), {
      title: t("volumeDetail.export.done", "Exported {{name}}", { name }),
      action: { label: t("volumeDetail.export.showInFolder", "Show in Folder"), run: () => void revealItemInDir(path) },
      invalidate: [],
    });
    setActivityOpen(true);
  };
  const importVolume = async () => {
    const path = await open({ title: t("volumeDetail.import.dialogTitle", "Import into {{name}}", { name }), filters: [{ name: t("volumeDetail.tarArchive", "Tar archive"), extensions: ["tar"] }] });
    if (typeof path !== "string") return;
    const ok = await confirm({
      title: t("volumeDetail.import.title", "Import into {{name}}?", { name }),
      body: t("volumeDetail.import.body", "Files from {{file}} are added to the volume. Files with the same names are overwritten; everything else is kept.", {
        file: path.split(/[\\/]/).pop() ?? "",
      }),
      confirmLabel: t("volumeDetail.import.confirm", "Import Files"),
    });
    if (!ok) return;
    runTask(engine, t("volumeDetail.import.task", "Import into {{name}}", { name }), (id, onOutput) => api.volumeJob(engine, { op: "import", volume: name, path }, id, onOutput), {
      title: t("volumeDetail.import.done", "Imported files into {{name}}", { name }),
      invalidate: ["files"],
    });
    setActivityOpen(true);
  };
  // The catalog's scanner reads an `action` prop as code and doesn't extract a t() inside one, so this is translated here.
  const copyMountPointLabel = t("volumeDetail.facts.copyMountPoint", "Copy mount point");

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/volumes">{t("volumeDetail.breadcrumb", "Volumes")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">
              <span title={name}>{shown}</span>
            </Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={<span title={name}>{shown}</span>}
          status={
            <>
              <span>{t("volumeDetail.status.driver", "{{driver}} driver", { driver: volume.driver })}</span>
              {origin.kind !== "none" && (
                <MetaItem>
                  <OriginNote origin={origin} noun="volume" />
                </MetaItem>
              )}
              <MetaItem>
                {users.isPending
                  ? t("volumeDetail.status.checking", "Checking use…")
                  : t("volumeDetail.status.usedBy", { "=0": "Not used by any container", one: "Used by {{count}} container", other: "Used by {{count}} containers" }, { count: inUse.length })}
              </MetaItem>
              {volume.createdAt && (
                <MetaItem title={formatDateTime(volume.createdAt)}>{t("volumeDetail.status.created", "Created {{when}}", { when: formatRelative(volume.createdAt) })}</MetaItem>
              )}
            </>
          }
          actions={
            <>
              <IconButton
                icon={Trash}
                label={t("volumeDetail.delete.label", "Delete volume {{name}}", { name: shown })}
                tooltip={t("volumeDetail.delete.tooltip", "Delete volume")}
                onPress={async () => {
                  const ok = await confirm({
                    title: t("volumeDetail.delete.title", "Delete volume {{name}}?", { name: shown }),
                    body: (
                      <>
                        {volume.cluster && <p>{clusterWarning("volume", t)}</p>}
                        <p>
                          {inUse.length
                            ? t(
                                "volumeDetail.delete.bodyInUse",
                                {
                                  one: "{{count}} container still uses it, so the engine will refuse. Remove that container first.",
                                  other: "{{count}} containers still use it, so the engine will refuse. Remove those containers first.",
                                },
                                { count: inUse.length },
                              )
                            : t("volumeDetail.delete.body", "All data in this volume is permanently deleted. This can't be undone. Export it first if you might need it.")}
                        </p>
                      </>
                    ),
                    confirmLabel: t("volumeDetail.delete.confirm", "Delete Volume"),
                  });
                  if (ok) remove.mutate({ id: name, name }, { onSuccess: () => navigate("/volumes") });
                }}
              />
              <ButtonGroup label={t("volumeDetail.dataActions", "Volume data")}>
                <Button icon={Download} onPress={() => void exportVolume()}>
                  {t("volumeDetail.export.label", "Export…")}
                </Button>
                <Button icon={Upload} onPress={() => void importVolume()}>
                  {t("volumeDetail.import.label", "Import…")}
                </Button>
                <Button icon={Copy} onPress={() => setCloning(name)}>
                  {t("volumeDetail.clone.label", "Clone…")}
                </Button>
              </ButtonGroup>
              <Button
                variant="primary"
                icon={Bookmark}
                onPress={() => {
                  setTaking(true);
                  if (tab !== "savepoints") setParams((p) => (p.set("tab", "savepoints"), p), { replace: true });
                }}
              >
                {t("volumeDetail.takeSavePoint", "Take Save Point…")}
              </Button>
            </>
          }
        />
        <Facts fold label={t("volumeDetail.facts.label", "About {{name}}", { name: shown })}>
          <Fact icon={HardDrive} label={t("volumeDetail.facts.driver", "Driver")}>
            {volume.driver}
          </Fact>
          <Fact
            icon={FolderInput}
            label={t("volumeDetail.facts.mountPoint", "Mount point")}
            wide
            action={volume.mountpoint ? <CopyButton value={volume.mountpoint} label={copyMountPointLabel} /> : undefined}
          >
            <span className="mono truncate fact-line" title={volume.mountpoint ?? undefined}>
              {volume.mountpoint ?? t("volumeDetail.facts.notReported", "Not reported")}
            </span>
          </Fact>
          <Fact icon={Boxes} label={t("volumeDetail.facts.usedBy", "Used by")}>
            {inUse.length ? inUse.map((u) => u.name).join(", ") : <span className="subtle">{t("volumeDetail.facts.noContainers", "No containers")}</span>}
          </Fact>
          {volume.createdAt && (
            <Fact icon={Calendar} label={t("volumeDetail.facts.created", "Created")}>
              <span title={formatDateTime(volume.createdAt)}>{formatRelative(volume.createdAt)}</span>
            </Fact>
          )}
        </Facts>
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("volumeDetail.tabs.label", "Volume views")}>
            <Tab id="files" className="tab">
              {t("volumeDetail.tabs.files", "Files")}
            </Tab>
            <Tab id="users" className="tab">
              {inUse.length ? t("volumeDetail.tabs.usedByCount", "Used By ({{count}})", { count: inUse.length }) : t("volumeDetail.tabs.usedBy", "Used By")}
            </Tab>
            <Tab id="savepoints" className="tab">
              {savedHere ? t("volumeDetail.tabs.savePointsCount", "Save Points ({{count}})", { count: savedHere }) : t("volumeDetail.tabs.savePoints", "Save Points")}
            </Tab>
            <Tab id="backups" className="tab">
              {t("volumeDetail.tabs.backups", "Backups")}
            </Tab>
            <Tab id="inspect" className="tab">
              {t("volumeDetail.tabs.inspect", "Inspect")}
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="files" className="tab-panel">
          <FileBrowser target={{ kind: "volume", name }} />
        </TabPanel>
        <TabPanel id="users" className="tab-panel">
          {users.error ? (
            <Banner tone="danger" icon={TriangleExclamationPoint} title={t("volumeDetail.users.error", "Couldn't check which containers use this volume")}>
              {users.error.message}
            </Banner>
          ) : inUse.length === 0 ? (
            <EmptyState title={t("volumeDetail.users.empty.title", "No containers use this volume")}>
              {t("volumeDetail.users.empty.body", "Mount it with {{command}} when you run a container.", { command: `-v ${name}:/path` })}
            </EmptyState>
          ) : (
            <ul className="usedby">
              {inUse.map((u) => (
                <li key={`${u.id}-${u.destination}`}>
                  <Link className="usedby-row" href={`/containers/${encodeURIComponent(u.id)}`}>
                    <Lamp
                      spec={{ tone: u.running ? "ok" : "idle", label: u.running ? t("volumeDetail.users.running", "Running") : t("volumeDetail.users.stopped", "Stopped"), icon: Boxes }}
                      hideLabel
                      size={14}
                    />
                    <span className="usedby-name">{u.name}</span>
                    <span className="mono subtle">→ {u.destination}</span>
                    {u.readOnly && <span className="tag">{t("volumeDetail.users.readOnly", "Read-only")}</span>}
                  </Link>
                </li>
              ))}
            </ul>
          )}
        </TabPanel>
        <TabPanel id="savepoints" className="tab-panel">
          <SavePointsTab volume={name} users={inUse} taking={taking} onTaking={setTaking} />
        </TabPanel>
        <TabPanel id="backups" className="tab-panel">
          <BackupsTab volume={name} users={inUse} />
        </TabPanel>
        <TabPanel id="inspect" className="tab-panel">
          {inspect.error ? (
            <Banner tone="danger" icon={TriangleExclamationPoint} title={t("volumeDetail.inspect.error", "Couldn't load details")}>
              {inspect.error.message}
            </Banner>
          ) : inspect.data ? (
            <JsonView value={inspect.data} label={t("volumeDetail.inspect.label", "Details for {{name}} as JSON", { name })} />
          ) : (
            <SkeletonRows rows={6} label={t("volumeDetail.inspect.loading", "Loading details")} />
          )}
        </TabPanel>
      </Tabs>
      <CloneDialog source={cloning} onClose={() => setCloning(null)} />
    </div>
  );
}
