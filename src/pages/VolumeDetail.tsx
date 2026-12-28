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
import { Banner, Button, ButtonGroup, EmptyState, FormDialog, IconButton, SkeletonRows } from "../components/ui";
import { api } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatDateTime, formatRelative, pluralize } from "../lib/format";
import { useInspect, useRemove, useVolumes } from "../lib/queries";
import { useSavePoints } from "../lib/savepoints";
import { useUi } from "../lib/ui";

const namePattern = /^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/;

function CloneDialog({ source, onClose }: { source: string | null; onClose: () => void }) {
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
      title="Clone a Volume"
      submitLabel="Clone"
      onSubmit={() => {
        const v = name.trim();
        const problem = !v
          ? "Enter a name for the new volume."
          : !namePattern.test(v)
            ? "Start with a letter or number, then use letters, numbers, _ . or -."
            : (volumes.data ?? []).some((x) => x.name === v)
              ? `A volume named ${v} already exists.`
              : null;
        setError(problem);
        if (problem || !source) return false;
        runTask(engine, `Clone ${source} to ${v}`, (id, onOutput) => api.volumeJob(engine, { op: "clone", volume: source, target: v }, id, onOutput), {
          title: `Cloned ${source} to ${v}`,
          action: { label: "View Volume", href: `/volumes/${encodeURIComponent(v)}` },
          invalidate: ["volumes"],
        });
        setActivityOpen(true);
        return true;
      }}
    >
      <p className="muted" style={{ margin: 0 }}>
        Copies everything in <span className="mono">{source}</span> into a new volume, keeping owners and permissions.
      </p>
      <TextField className="field" value={name} onChange={(v) => (setName(v), setError(null))} isInvalid={!!error} autoFocus name="clone-name">
        <Label className="field-label">New volume name</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          Containers using {source} keep using it; point them at the copy when you're ready.
        </Text>
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
    </FormDialog>
  );
}

export function VolumeDetailPage() {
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
  const focus = useDetailFocus();
  const [cloning, setCloning] = useState<string | null>(null);
  const [taking, setTaking] = useState(false);
  const users = useQuery({ queryKey: [engine, "volumes", "users", name], queryFn: () => api.volumeUsers(engine, name), staleTime: 5_000 });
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
        <SkeletonRows rows={3} label="Loading volume" />
      </div>
    );
  }
  if (!volume) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="This volume no longer exists"
          actions={
            <Button variant="primary" onPress={() => navigate("/volumes")}>
              Back to Volumes
            </Button>
          }
        >
          It may have been removed from another window or the terminal.
        </EmptyState>
      </div>
    );
  }

  const inUse = users.data ?? [];
  const exportVolume = async () => {
    const path = await save({ title: `Export ${name}`, defaultPath: `${name}.tar`, filters: [{ name: "Tar archive", extensions: ["tar"] }] });
    if (!path) return;
    runTask(engine, `Export ${name}`, (id, onOutput) => api.volumeJob(engine, { op: "export", volume: name, path }, id, onOutput), {
      title: `Exported ${name}`,
      action: { label: "Show in Folder", run: () => void revealItemInDir(path) },
      invalidate: [],
    });
    setActivityOpen(true);
  };
  const importVolume = async () => {
    const path = await open({ title: `Import into ${name}`, filters: [{ name: "Tar archive", extensions: ["tar"] }] });
    if (typeof path !== "string") return;
    const ok = await confirm({
      title: `Import into ${name}?`,
      body: `Files from ${path.split(/[\\/]/).pop()} are added to the volume. Files with the same names are overwritten; everything else is kept.`,
      confirmLabel: "Import Files",
    });
    if (!ok) return;
    runTask(engine, `Import into ${name}`, (id, onOutput) => api.volumeJob(engine, { op: "import", volume: name, path }, id, onOutput), {
      title: `Imported files into ${name}`,
      invalidate: ["files"],
    });
    setActivityOpen(true);
  };

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/volumes">Volumes</Link>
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
              <span>{volume.driver} driver</span>
              <MetaItem>{users.isPending ? "Checking use…" : inUse.length ? `Used by ${pluralize(inUse.length, "container")}` : "Not used by any container"}</MetaItem>
              {volume.createdAt && <MetaItem title={formatDateTime(volume.createdAt)}>Created {formatRelative(volume.createdAt)}</MetaItem>}
            </>
          }
          actions={
            <>
              <IconButton
                icon={Trash}
                label={`Delete volume ${name}`}
                tooltip="Delete volume"
                onPress={async () => {
                  const ok = await confirm({
                    title: `Delete volume ${name}?`,
                    body: inUse.length
                      ? `${pluralize(inUse.length, "container")} still use it, so the engine will refuse. Remove those containers first.`
                      : "All data in this volume is permanently deleted. This can't be undone. Export it first if you might need it.",
                    confirmLabel: "Delete Volume",
                  });
                  if (ok) remove.mutate({ id: name, name }, { onSuccess: () => navigate("/volumes") });
                }}
              />
              <ButtonGroup label="Volume data">
                <Button icon={Download} onPress={() => void exportVolume()}>
                  Export…
                </Button>
                <Button icon={Upload} onPress={() => void importVolume()}>
                  Import…
                </Button>
                <Button icon={Copy} onPress={() => setCloning(name)}>
                  Clone…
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
                Take Save Point…
              </Button>
            </>
          }
        />
        <Facts label={`About ${name}`}>
          <Fact icon={HardDrive} label="Driver">
            {volume.driver}
          </Fact>
          <Fact icon={FolderInput} label="Mount point" wide action={volume.mountpoint ? <CopyButton value={volume.mountpoint} label="Copy mount point" /> : undefined}>
            <span className="mono truncate fact-line" title={volume.mountpoint ?? undefined}>
              {volume.mountpoint ?? "Not reported"}
            </span>
          </Fact>
          <Fact icon={Boxes} label="Used by">
            {inUse.length ? inUse.map((u) => u.name).join(", ") : <span className="subtle">No containers</span>}
          </Fact>
          {volume.createdAt && (
            <Fact icon={Calendar} label="Created">
              <span title={formatDateTime(volume.createdAt)}>{formatRelative(volume.createdAt)}</span>
            </Fact>
          )}
        </Facts>
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="Volume views">
            <Tab id="files" className="tab">
              Files
            </Tab>
            <Tab id="users" className="tab">
              Used By{inUse.length ? ` (${inUse.length})` : ""}
            </Tab>
            <Tab id="savepoints" className="tab">
              Save Points{savedHere ? ` (${savedHere})` : ""}
            </Tab>
            <Tab id="backups" className="tab">
              Backups
            </Tab>
            <Tab id="inspect" className="tab">
              Inspect
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="files" className="tab-panel">
          <FileBrowser target={{ kind: "volume", name }} />
        </TabPanel>
        <TabPanel id="users" className="tab-panel">
          {users.error ? (
            <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't check which containers use this volume">
              {users.error.message}
            </Banner>
          ) : inUse.length === 0 ? (
            <EmptyState title="No containers use this volume">Mount it with -v {name}:/path when you run a container.</EmptyState>
          ) : (
            <ul className="usedby">
              {inUse.map((u) => (
                <li key={`${u.id}-${u.destination}`}>
                  <Link className="usedby-row" href={`/containers/${encodeURIComponent(u.id)}`}>
                    <Lamp spec={{ tone: u.running ? "ok" : "idle", label: u.running ? "Running" : "Stopped", icon: Boxes }} hideLabel size={14} />
                    <span className="usedby-name">{u.name}</span>
                    <span className="mono subtle">→ {u.destination}</span>
                    {u.readOnly && <span className="tag">Read-only</span>}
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
      <CloneDialog source={cloning} onClose={() => setCloning(null)} />
    </div>
  );
}
