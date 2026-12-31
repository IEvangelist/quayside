import { useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Download, FileArchive, FolderInput, ShipWheel, Tag, TriangleExclamationPoint, Upload } from "lucide-react";
import { useEffect, useState } from "react";
import { FieldError, Input, Label, Text, TextField } from "react-aria-components";
import { api, type EngineErrorPayload } from "../lib/api";
import { useActivity, useStillShown } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { T, t, useT } from "../lib/i18n";
import { kubeApi, refreshKubeCluster, useKnownKubeCluster } from "../lib/kube";
import { registryOf } from "../lib/registry";
import { useUi } from "../lib/ui";
import { Banner, type MenuAction } from "./ui";
import { FormDialog } from "./pageControls";

const basename = (path: string) => path.split(/[\\/]/).pop() ?? path;
const fileSafe = (reference: string) => reference.replace(/[\\/:*?"<>|@]+/g, "-");
const referencePattern = /^[a-z0-9]+([._-][a-z0-9]+)*(:[0-9]+)?(\/[a-z0-9]+([._-][a-z0-9]+)*)*(:[\w][\w.-]{0,127})?$/;

export function validateNewReference(value: string): string | null {
  const v = value.trim();
  if (!v) return t("imageActions.reference.empty", "Enter a name, like {{example}}.", { example: "ghcr.io/you/app:1.0" });
  if (/[A-Z]/.test(v.split(":")[0])) return t("imageActions.reference.lowercase", "Repository names are lowercase.");
  if (!referencePattern.test(v)) return t("imageActions.reference.invalid", "Use {{format}} with letters, numbers, {{symbols}} and {{slash}}.", { format: "registry/name:tag", symbols: ". _ -", slash: "/" });
  return null;
}

/** Docker Hub only accepts pushes to a namespace you own, never the official `library` images. */
function needsNamespace(reference: string) {
  return registryOf(reference) === "docker.io" && !reference.split(":")[0].replace(/^docker\.io\//, "").includes("/");
}

/** Tag, push, save and load for images, plus the dialogs they need. */
export function useImageActions() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { push, runTask, notify } = useActivity();
  const stillShown = useStillShown();
  const { setActivityOpen } = useUi();
  // Only Load into Quayside's Cluster needs the cluster, so its status is read as an image menu opens, not kept fresh on a timer.
  const cluster = useKnownKubeCluster();
  const [tagging, setTagging] = useState<string | null>(null);
  const [importing, setImporting] = useState<string | null>(null);

  const actions = {
    tag: (reference: string) => setTagging(reference),
    push: (reference: string) => {
      if (needsNamespace(reference)) {
        notify(
          {
            tone: "warn",
            title: t("imageActions.push.needsTagTitle", "Tag {{reference}} before pushing it", { reference }),
            description: t("imageActions.push.needsTag", "Docker Hub only accepts images under your own account, like {{example}}. Tag it with that name, then push the new tag.", { example: "you/app:1.0" }),
            action: {
              label: t("imageActions.tag", "Tag…"),
              run: () => setTagging(reference),
              applies: stillShown,
              gone: t("imageActions.tagGone", "Tag… works only on the page that showed this. Tag {{reference}} from Images.", { reference }),
            },
          },
          "info",
        );
        return;
      }
      push(engine, reference);
      setActivityOpen(true);
    },
    save: async (reference: string) => {
      const title = t("imageActions.save.title", "Save {{reference}}", { reference });
      const path = await save({ title, defaultPath: `${fileSafe(reference)}.tar`, filters: [{ name: t("imageActions.archive", "Image archive"), extensions: ["tar"] }] });
      if (!path) return;
      runTask(engine, title, { op: "save", references: [reference], path }, { title: t("imageActions.save.done", "Saved {{reference}}", { reference }), action: { label: t("imageActions.showInFolder", "Show in Folder"), run: () => void revealItemInDir(path) } });
      setActivityOpen(true);
    },
    load: async () => {
      const path = await open({ title: t("imageActions.load.title", "Load images from an archive"), filters: [{ name: t("imageActions.archive", "Image archive"), extensions: ["tar", "gz", "tgz"] }] });
      if (!path || Array.isArray(path)) return;
      runTask(engine, t("imageActions.load.task", "Load {{file}}", { file: basename(path) }), { op: "load", path }, { title: t("imageActions.load.done", "Loaded images from {{file}}", { file: basename(path) }), action: { label: t("imageActions.viewImages", "View Images"), href: "/images" } });
      setActivityOpen(true);
    },
    importFilesystem: async () => {
      const path = await open({ title: t("imageActions.importFile.title", "Import a filesystem tarball"), filters: [{ name: t("imageActions.importFile.filter", "Filesystem tarball"), extensions: ["tar", "gz", "tgz"] }] });
      if (path && !Array.isArray(path)) setImporting(path);
    },
    /** Copies the image into Quayside's cluster, so pods use it without a registry. */
    loadIntoCluster: (reference: string) => {
      runTask(engine, t("imageActions.cluster.task", "Load {{reference}} into Quayside's cluster", { reference }), (id, onOutput) => kubeApi.clusterLoadImage(engine, reference, id, onOutput), {
        title: t("imageActions.cluster.done", "{{reference}} is in Quayside's cluster", { reference }),
      });
      setActivityOpen(true);
    },
  };

  const menuFor = (reference: string | null): MenuAction[] => [
    { id: "tag", label: t("imageActions.tag", "Tag…"), icon: Tag, disabled: !reference },
    { id: "push", label: t("imageActions.push.label", "Push"), icon: Upload, disabled: !reference, hint: reference ? undefined : t("imageActions.push.tagFirst", "Tag it first") },
    { id: "save", label: t("imageActions.save.label", "Save to File…"), icon: Download, disabled: !reference },
    ...(cluster?.state === "running" ? [{ id: "kube", label: t("imageActions.cluster.label", "Load into Quayside's Cluster"), icon: ShipWheel, disabled: !reference } satisfies MenuAction] : []),
  ];

  /** What an image menu calls as it opens: reads the cluster's status when it's more than a few minutes old. */
  const menuOpened = () => refreshKubeCluster(queryClient);
  /** Whether menus offer Load into Quayside's Cluster, for lists that render their rows' menus ahead. */
  const clusterRunning = cluster?.state === "running";

  const handle = (id: string, reference: string | null) => {
    if (!reference) return false;
    if (id === "tag") actions.tag(reference);
    else if (id === "push") actions.push(reference);
    else if (id === "save") void actions.save(reference);
    else if (id === "kube") actions.loadIntoCluster(reference);
    else return false;
    return true;
  };

  const dialogs = (
    <>
      <TagDialog
        source={tagging}
        onClose={() => setTagging(null)}
        onTagged={(target) => {
          void queryClient.invalidateQueries({ queryKey: [engine, "images"] });
          notify({ tone: "ok", title: t("imageActions.tagged", "Tagged as {{reference}}", { reference: target }), action: { label: t("imageActions.push.label", "Push"), run: () => actions.push(target) } }, "success");
        }}
      />
      <ImportDialog
        path={importing}
        onClose={() => setImporting(null)}
        onImport={(reference) => {
          const path = importing!;
          runTask(
            engine,
            t("imageActions.import.task", "Import {{file}}", { file: basename(path) }),
            { op: "import", path, reference },
            { title: t("imageActions.import.done", "Imported {{name}}", { name: reference || basename(path) }), action: { label: t("imageActions.viewImages", "View Images"), href: "/images" } },
          );
          setActivityOpen(true);
        }}
      />
    </>
  );

  return { ...actions, menuFor, menuOpened, clusterRunning, handle, dialogs };
}

export const importMenu: MenuAction[] = [
  {
    id: "load",
    get label() {
      return t("imageActions.importMenu.load", "Load Image Archive…");
    },
    icon: FileArchive,
    get hint() {
      return t("imageActions.importMenu.loadHint", "{{extension}} from save", { extension: ".tar" });
    },
  },
  {
    id: "import",
    get label() {
      return t("imageActions.importMenu.import", "Import Filesystem Tarball…");
    },
    icon: FolderInput,
  },
];

function TagDialog({ source, onClose, onTagged }: { source: string | null; onClose: () => void; onTagged: (target: string) => void }) {
  const t = useT();
  const engine = useActiveKind();
  const [target, setTarget] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [failure, setFailure] = useState<EngineErrorPayload | null>(null);
  const [pending, setPending] = useState(false);
  useEffect(() => {
    setTarget(source ?? "");
    setError(null);
    setFailure(null);
  }, [source]);
  return (
    <FormDialog
      isOpen={source !== null}
      onOpenChange={(o) => !o && !pending && onClose()}
      title={t("imageActions.tagDialog.title", "Tag an Image")}
      submitLabel={t("imageActions.tagDialog.submit", "Add Tag")}
      isPending={pending}
      onSubmit={async () => {
        const problem = validateNewReference(target) ?? (target.trim() === source ? t("imageActions.tagDialog.same", "Choose a different name or tag.") : null);
        setError(problem);
        if (problem || !source) return false;
        setPending(true);
        try {
          await api.tagImage(engine, source, target.trim());
          onTagged(target.trim());
          onClose();
          return true;
        } catch (e) {
          setFailure(e as EngineErrorPayload);
          return false;
        } finally {
          setPending(false);
        }
      }}
    >
      {failure && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("imageActions.tagDialog.failed", "Couldn't add the tag")}>
          {failure.message}
        </Banner>
      )}
      <p className="muted" style={{ margin: 0 }}>
        <T id="imageActions.tagDialog.intro" message="Adds another name for {{source}}. Both names point at the same image, so nothing is copied." values={{ source: <span className="mono">{source}</span> }} />
      </p>
      <TextField className="field" value={target} onChange={(v) => (setTarget(v), setError(null))} isInvalid={!!error} autoFocus name="tag-target">
        <Label className="field-label">{t("imageActions.tagDialog.newName", "New name")}</Label>
        {/* i18n-ignore: an example image reference */}
        <Input className="input mono" spellCheck={false} autoComplete="off" placeholder="ghcr.io/you/app:1.0…" />
        <Text slot="description" className="field-description">
          {t("imageActions.tagDialog.hint", "To push, include the registry and your account: {{registryExample}}, or {{hubExample}} for Docker Hub.", { registryExample: "ghcr.io/you/app:1.0", hubExample: "you/app:1.0" })}
        </Text>
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
    </FormDialog>
  );
}

function ImportDialog({ path, onClose, onImport }: { path: string | null; onClose: () => void; onImport: (reference: string) => void }) {
  const t = useT();
  const [reference, setReference] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setReference(path ? `${basename(path).replace(/\.(tar|tgz|tar\.gz|gz)$/i, "").toLowerCase().replace(/[^a-z0-9._-]+/g, "-")}:latest` : "");
    setError(null);
  }, [path]);
  return (
    <FormDialog
      isOpen={path !== null}
      onOpenChange={(o) => !o && onClose()}
      title={t("imageActions.importDialog.title", "Import a Filesystem Tarball")}
      submitLabel={t("imageActions.importDialog.submit", "Import")}
      onSubmit={() => {
        const problem = reference.trim() ? validateNewReference(reference) : null;
        setError(problem);
        if (problem) return false;
        onImport(reference.trim());
        return true;
      }}
    >
      <p className="muted" style={{ margin: 0 }}>
        <T
          id="imageActions.importDialog.intro"
          message="Creates a single-layer image from {{file}}, such as a root filesystem exported from a container. Use Load for archives made with Save."
          values={{ file: <span className="mono">{path ? basename(path) : ""}</span> }}
        />
      </p>
      <TextField className="field" value={reference} onChange={(v) => (setReference(v), setError(null))} isInvalid={!!error} autoFocus name="import-name">
        <Label className="field-label">{t("imageActions.importDialog.name", "Image name")}</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" />
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
    </FormDialog>
  );
}
