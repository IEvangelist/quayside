import { useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Blocks, Circle, FolderOpen, Puzzle, ShieldEllipsis, Trash, TriangleExclamationPoint, type LucideIcon } from "lucide-react";
import { useNavigate } from "react-router";
import { useActivity } from "../../lib/activity";
import type { EngineErrorPayload, EngineKind } from "../../lib/api";
import { useActiveKind } from "../../lib/engine";
import { extApi, EXTENSIONS_KEY, permissionLines } from "../../lib/extensions";
import {
  contributionSummary,
  pageHref,
  qextApi,
  QEXT_KEY,
  sourceText,
  stateOf,
  useExtensionIconUrl,
  type ExtensionState,
  type Prepared,
  type QuaysideExtension,
  type Review,
} from "../../lib/quaysideExtensions";
import { useUi } from "../../lib/ui";
import { Lamp, type LampSpec } from "../status";
import { Button } from "../ui";

/** The Quayside side of the Extensions page: cards for installed extensions, and installing one from a folder or an image. */

export function QuaysideIcon({ ext, size = 20 }: { ext: QuaysideExtension; size?: number }) {
  const icon = useExtensionIconUrl(ext);
  return icon.data ? <img src={icon.data} alt="" width={size} height={size} className="extension-icon" /> : <Puzzle size={size} className="extension-icon" aria-hidden="true" />;
}

const STATE_LAMP: Record<ExtensionState, (ext: QuaysideExtension) => LampSpec> = {
  on: () => ({ tone: "ok", label: "On", icon: Circle, filled: true }),
  off: () => ({ tone: "idle", label: "Off", icon: Circle }),
  problems: (ext) => ({ tone: "danger", label: ext.problems.length === 1 ? "1 problem" : `${ext.problems.length} problems`, icon: TriangleExclamationPoint }),
  review: () => ({ tone: "warn", label: "Update to review", icon: ShieldEllipsis }),
};

export function extensionLamp(ext: QuaysideExtension): LampSpec {
  return STATE_LAMP[stateOf(ext)](ext);
}

function failure(e: unknown): string {
  return (e as EngineErrorPayload)?.message ?? String(e);
}

/** Every way the page changes an installed extension, each saying what happened. */
export function useQuaysideActions(ask: (review: Review) => Promise<boolean>) {
  const engine = useActiveKind();
  const { runTask, notify } = useActivity();
  const { confirm } = useUi();
  const client = useQueryClient();
  const refresh = () => client.invalidateQueries({ queryKey: QEXT_KEY });

  const setEnabled = async (ext: QuaysideExtension, enabled: boolean) => {
    try {
      await qextApi.setEnabled(ext.manifest.id, enabled);
      await refresh();
      notify({ tone: "ok", title: `${ext.manifest.name} is ${enabled ? "on" : "off"}` }, "info");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't turn ${enabled ? "on" : "off"} ${ext.manifest.name}`, description: failure(e) }, "failure");
    }
  };

  const remove = async (ext: QuaysideExtension) => {
    const dev = ext.source.kind === "folder";
    const ok = await confirm({
      title: `Remove ${ext.manifest.name}?`,
      body: dev
        ? `Quayside ${ext.manifest.backend ? "stops its backend and " : ""}forgets it. Its folder stays where it is.`
        : `Quayside ${ext.manifest.backend ? "stops its backend, deletes its volumes, " : ""}deletes its files and removes ${sourceText(ext.source)}.`,
      confirmLabel: "Remove",
    });
    if (!ok) return false;
    runTask(engine ?? "wslc", `Remove ${ext.manifest.name}`, (jobId, onOutput) => qextApi.remove(engine ?? null, ext.manifest.id, jobId, onOutput).finally(() => void refresh()), {
      title: `Removed ${ext.manifest.name}`,
      invalidate: ext.source.kind === "image" ? ["images"] : [],
    });
    return true;
  };

  const reviewUpdate = async (ext: QuaysideExtension) => {
    try {
      const review = await qextApi.review(ext.manifest.id);
      if (!(await ask(review))) return;
      await qextApi.accept(ext.manifest.id);
      await refresh();
      notify({ tone: "ok", title: `${ext.manifest.name} ${review.manifest.version} is in use` }, "success");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't update ${ext.manifest.name}`, description: failure(e) }, "failure");
    }
  };

  const reload = async (ext: QuaysideExtension) => {
    try {
      await qextApi.reload(ext.manifest.id);
      await refresh();
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't read ${ext.manifest.name}'s folder`, description: failure(e) }, "failure");
    }
  };

  return { setEnabled, remove, reviewUpdate, reload };
}

/** Installs what was prepared once the user allows it, or discards it. Throws a cancellation when they don't. */
async function installPrepared(prepared: Prepared, ask: (review: Review) => Promise<boolean>, jobId: string, onOutput: (line: string) => void) {
  if (prepared.problems.length) {
    const lines = prepared.problems.map((p) => (p.path ? `${p.path}: ${p.message}` : p.message));
    const message = lines.length === 1 ? `quayside-extension.json has a problem: ${lines[0]}` : `quayside-extension.json has ${lines.length} problems. The first: ${lines[0]}`;
    throw { code: "invalidInput", message, detail: lines.join("\n") } satisfies EngineErrorPayload;
  }
  const review = prepared.review!;
  if (!(await ask(review))) {
    await qextApi.discard(review.manifest.id);
    throw { code: "cancelled", message: "Not installed", detail: null } satisfies EngineErrorPayload;
  }
  return qextApi.install(review.manifest.id, jobId, onOutput);
}

/** Install from a folder (dev mode) or from an image. An image of a Docker Desktop extension installs as one. */
export function useQuaysideInstall(ask: (review: Review) => Promise<boolean>) {
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const { confirm } = useUi();
  const client = useQueryClient();
  const navigate = useNavigate();
  const refresh = () => void client.invalidateQueries({ queryKey: QEXT_KEY });
  // The toast opens what was installed; nothing moves the page while someone works elsewhere.
  const openIt = (get: () => QuaysideExtension | null) => ({
    label: "Open It",
    run: () => {
      const ext = get();
      navigate(ext ? pageHref(ext.manifest.id, ext.manifest.contributes.pages[0]?.id) : "/extensions");
    },
  });

  const fromFolder = async (path?: string) => {
    const picked = path ?? (await openDialog({ directory: true, multiple: false, title: "Choose an extension's folder" }));
    if (typeof picked !== "string") return;
    const name = picked.split(/[\\/]/).filter(Boolean).pop() ?? picked;
    let installed: QuaysideExtension | null = null;
    runTask(
      engine ?? "wslc",
      `Install ${name} from its folder`,
      async (jobId, onOutput) => {
        installed = await installPrepared(await qextApi.prepareFolder(picked), ask, jobId, onOutput);
      },
      { title: `Installed ${name} in dev mode`, action: openIt(() => installed), invalidate: [], after: refresh },
    );
  };

  const fromImage = (image: string) => {
    const kind: EngineKind = engine ?? "wslc";
    let installed: QuaysideExtension | null = null;
    runTask(
      kind,
      `Install ${image}`,
      async (jobId, onOutput) => {
        const prepared = await qextApi.prepareImage(kind, image, jobId, onOutput);
        if (!prepared.dockerExtension) {
          installed = await installPrepared(prepared, ask, jobId, onOutput);
          return;
        }
        // A Docker Desktop extension: the image is pulled, so its own install is quick.
        onOutput("It's a Docker Desktop extension. Installing it as one.");
        const docker = await extApi.prepare(kind, image, jobId, onOutput);
        const ext = docker.extension;
        const ok = await confirm({
          title: `${docker.replaces ? "Update" : "Install"} ${ext.title}?`,
          body: (
            <>
              <p>
                {ext.vendor ? `${ext.vendor}'s` : "This"} Docker Desktop extension, from <span className="mono">{ext.image}</span>
                {docker.replaces ? `, replacing ${docker.replaces}` : ""}.
              </p>
              <ul className="extension-permissions">
                {permissionLines(docker.permissions, ext).map((line) => (
                  <li key={line}>{line}</li>
                ))}
              </ul>
            </>
          ),
          confirmLabel: docker.replaces ? "Update" : "Install",
          tone: "primary",
        });
        if (!ok) {
          await extApi.discard(ext.id);
          throw { code: "cancelled", message: "Not installed", detail: null } satisfies EngineErrorPayload;
        }
        await extApi.install(ext.id, jobId, onOutput);
        await client.invalidateQueries({ queryKey: EXTENSIONS_KEY });
      },
      { title: `Installed ${image}`, action: openIt(() => installed), invalidate: ["images"], after: refresh },
    );
  };

  return { fromFolder, fromImage };
}

function Fact({ icon: Icon, children }: { icon: LucideIcon; children: string }) {
  return (
    <span className="qext-card-fact subtle">
      <Icon size={12} aria-hidden="true" />
      <span>{children}</span>
    </span>
  );
}

export function QuaysideCard({ ext, actions }: { ext: QuaysideExtension; actions: ReturnType<typeof useQuaysideActions> }) {
  const navigate = useNavigate();
  const m = ext.manifest;
  const state = stateOf(ext);
  const dev = ext.source.kind === "folder";
  return (
    <article className="repo-card extension-card qext-card" aria-label={m.name} data-state={state}>
      <span className="repo-card-head">
        <QuaysideIcon ext={ext} />
        <span className="repo-card-name">{m.name}</span>
        <span className="qext-chips">
          {dev && (
            <span className="labs-chip stencil qext-chip" data-tone="dev" title="Installed from a folder: it loads again when its files change">
              Dev
            </span>
          )}
          <span className="labs-chip stencil qext-chip" data-tone="kind">
            Quayside
          </span>
        </span>
      </span>
      <span className="qext-card-meta">
        <span className="subtle extension-vendor">
          {m.publisher} · {m.version}
        </span>
        <Lamp spec={extensionLamp(ext)} />
      </span>
      <span className="repo-card-desc">{m.description || <span className="subtle">No description</span>}</span>
      <Fact icon={Blocks}>{contributionSummary(m)}</Fact>
      <span className="mono subtle truncate extension-image" translate="no" title={sourceText(ext.source)}>
        {sourceText(ext.source)}
      </span>
      <span className="extension-actions">
        {state === "review" && (
          <Button size="sm" variant="primary" onPress={() => void actions.reviewUpdate(ext)}>
            Review Update
          </Button>
        )}
        {ext.enabled && state !== "review" && (
          <Button size="sm" variant="primary" onPress={() => navigate(pageHref(m.id, m.contributes.pages[0]?.id))}>
            Open
          </Button>
        )}
        <Button size="sm" onPress={() => void actions.setEnabled(ext, !ext.enabled)}>
          {ext.enabled ? "Turn Off" : "Turn On"}
        </Button>
        <Button size="sm" variant="quiet" icon={Trash} onPress={() => void actions.remove(ext)}>
          Remove
        </Button>
      </span>
    </article>
  );
}

/** Installing from a folder, beside the image field. */
export function FolderButton({ onPress }: { onPress: () => void }) {
  return (
    <Button icon={FolderOpen} onPress={onPress}>
      Install from Folder…
    </Button>
  );
}
