import { useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Blocks, Circle, FolderOpen, Puzzle, ShieldEllipsis, Trash, TriangleExclamationPoint, type LucideIcon } from "lucide-react";
import { useNavigate } from "react-router";
import { useActivity } from "../../lib/activity";
import type { EngineErrorPayload, EngineKind } from "../../lib/api";
import { useActiveKind } from "../../lib/engine";
import { extApi, EXTENSIONS_KEY, permissionLines } from "../../lib/extensions";
import { T, t, useT } from "../../lib/i18n";
import {
  pageHref,
  qextApi,
  QEXT_KEY,
  type Prepared,
  type QuaysideExtension,
  type Review,
} from "../../lib/quaysideExtensions";
import { contributionSummary, sourceText, stateOf, useExtensionIconUrl, type ExtensionState } from "../../lib/quaysideExtensionsHost";
import { useUi } from "../../lib/ui";
import { Lamp, type LampSpec } from "../status";
import { Button } from "../ui";

/** The Quayside side of the Extensions page: cards for installed extensions, and installing one from a folder or an image. */

export function QuaysideIcon({ ext, size = 20 }: { ext: QuaysideExtension; size?: number }) {
  const icon = useExtensionIconUrl(ext);
  return icon.data ? <img src={icon.data} alt="" width={size} height={size} className="extension-icon" /> : <Puzzle size={size} className="extension-icon" aria-hidden="true" />;
}

const STATE_LAMP: Record<ExtensionState, (ext: QuaysideExtension) => LampSpec> = {
  on: () => ({ tone: "ok", label: t("installedExtension.state.on", "On"), icon: Circle, filled: true }),
  off: () => ({ tone: "idle", label: t("installedExtension.state.off", "Off"), icon: Circle }),
  problems: (ext) => ({
    tone: "danger",
    label: t("installedExtension.state.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: ext.problems.length }),
    icon: TriangleExclamationPoint,
  }),
  review: () => ({ tone: "warn", label: t("installedExtension.state.review", "Update to review"), icon: ShieldEllipsis }),
};

export function extensionLamp(ext: QuaysideExtension): LampSpec {
  return STATE_LAMP[stateOf(ext)](ext);
}

function failure(e: unknown): string {
  return (e as EngineErrorPayload)?.message ?? String(e);
}

/** Every way the page changes an installed extension, each saying what happened. */
export function useQuaysideActions(ask: (review: Review) => Promise<boolean>) {
  const t = useT();
  const engine = useActiveKind();
  const { runTask, notify } = useActivity();
  const { confirm } = useUi();
  const client = useQueryClient();
  const refresh = () => client.invalidateQueries({ queryKey: QEXT_KEY });

  const setEnabled = async (ext: QuaysideExtension, enabled: boolean) => {
    const name = ext.manifest.name;
    try {
      await qextApi.setEnabled(ext.manifest.id, enabled);
      await refresh();
      notify({ tone: "ok", title: enabled ? t("installedExtension.enabled.on", "{{name}} is on", { name }) : t("installedExtension.enabled.off", "{{name}} is off", { name }) }, "info");
    } catch (e) {
      notify(
        {
          tone: "danger",
          title: enabled ? t("installedExtension.enabled.onFailed", "Couldn't turn on {{name}}", { name }) : t("installedExtension.enabled.offFailed", "Couldn't turn off {{name}}", { name }),
          description: failure(e),
        },
        "failure",
      );
    }
  };

  const remove = async (ext: QuaysideExtension) => {
    const name = ext.manifest.name;
    const source = sourceText(ext.source);
    const dev = ext.source.kind === "folder";
    const ok = await confirm({
      title: t("installedExtension.remove.confirm.title", "Remove {{name}}?", { name }),
      body: dev
        ? ext.manifest.backend
          ? t("installedExtension.remove.confirm.folderBackend", "Quayside stops its backend and forgets it. Its folder stays where it is.")
          : t("installedExtension.remove.confirm.folder", "Quayside forgets it. Its folder stays where it is.")
        : ext.manifest.backend
          ? t("installedExtension.remove.confirm.imageBackend", "Quayside stops its backend, deletes its volumes, deletes its files and removes {{source}}.", { source })
          : t("installedExtension.remove.confirm.image", "Quayside deletes its files and removes {{source}}.", { source }),
      confirmLabel: t("installedExtension.remove.action", "Remove"),
    });
    if (!ok) return false;
    runTask(engine ?? "wslc", t("installedExtension.remove.task", "Remove {{name}}", { name }), (jobId, onOutput) => qextApi.remove(engine ?? null, ext.manifest.id, jobId, onOutput).finally(() => void refresh()), {
      title: t("installedExtension.remove.done", "Removed {{name}}", { name }),
      invalidate: ext.source.kind === "image" ? ["images"] : [],
    });
    return true;
  };

  const reviewUpdate = async (ext: QuaysideExtension) => {
    const name = ext.manifest.name;
    try {
      const review = await qextApi.review(ext.manifest.id);
      if (!(await ask(review))) return;
      await qextApi.accept(ext.manifest.id);
      await refresh();
      notify({ tone: "ok", title: t("installedExtension.update.done", "{{name}} {{version}} is in use", { name, version: review.manifest.version }) }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("installedExtension.update.failed", "Couldn't update {{name}}", { name }), description: failure(e) }, "failure");
    }
  };

  const reload = async (ext: QuaysideExtension) => {
    try {
      await qextApi.reload(ext.manifest.id);
      await refresh();
    } catch (e) {
      notify({ tone: "danger", title: t("installedExtension.reload.failed", "Couldn't read {{name}}'s folder", { name: ext.manifest.name }), description: failure(e) }, "failure");
    }
  };

  return { setEnabled, remove, reviewUpdate, reload };
}

/** Installs what was prepared once the user allows it, or discards it. Throws a cancellation when they don't. */
async function installPrepared(prepared: Prepared, ask: (review: Review) => Promise<boolean>, jobId: string, onOutput: (line: string) => void) {
  if (prepared.problems.length) {
    const lines = prepared.problems.map((p) => (p.path ? `${p.path}: ${p.message}` : p.message));
    const message = t(
      "installedExtension.install.problems",
      { one: "quayside-extension.json has a problem: {{first}}", other: "quayside-extension.json has {{count}} problems. The first: {{first}}" },
      { count: lines.length, first: lines[0] },
    );
    throw { code: "invalidInput", message, detail: lines.join("\n") } satisfies EngineErrorPayload;
  }
  const review = prepared.review!;
  if (!(await ask(review))) {
    await qextApi.discard(review.manifest.id);
    throw { code: "cancelled", message: t("installedExtension.install.cancelled", "Not installed"), detail: null } satisfies EngineErrorPayload;
  }
  return qextApi.install(review.manifest.id, jobId, onOutput);
}

/** Install from a folder (dev mode) or from an image. An image of a Docker Desktop extension installs as one. */
export function useQuaysideInstall(ask: (review: Review) => Promise<boolean>) {
  const t = useT();
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const { confirm } = useUi();
  const client = useQueryClient();
  const navigate = useNavigate();
  const refresh = () => void client.invalidateQueries({ queryKey: QEXT_KEY });
  // The toast opens what was installed; nothing moves the page while someone works elsewhere.
  const openIt = (get: () => QuaysideExtension | null) => ({
    label: t("installedExtension.install.open", "Open It"),
    run: () => {
      const ext = get();
      navigate(ext ? pageHref(ext.manifest.id, ext.manifest.contributes.pages[0]?.id) : "/extensions");
    },
  });

  const fromFolder = async (path?: string) => {
    const picked = path ?? (await openDialog({ directory: true, multiple: false, title: t("installedExtension.install.folder.pick", "Choose an extension's folder") }));
    if (typeof picked !== "string") return;
    const name = picked.split(/[\\/]/).filter(Boolean).pop() ?? picked;
    let installed: QuaysideExtension | null = null;
    runTask(
      engine ?? "wslc",
      t("installedExtension.install.folder.task", "Install {{name}} from its folder", { name }),
      async (jobId, onOutput) => {
        installed = await installPrepared(await qextApi.prepareFolder(picked), ask, jobId, onOutput);
      },
      { title: t("installedExtension.install.folder.done", "Installed {{name}} in dev mode", { name }), action: openIt(() => installed), invalidate: [], after: refresh },
    );
  };

  const fromImage = (image: string) => {
    const kind: EngineKind = engine ?? "wslc";
    let installed: QuaysideExtension | null = null;
    runTask(
      kind,
      t("installedExtension.install.image.task", "Install {{image}}", { image }),
      async (jobId, onOutput) => {
        const prepared = await qextApi.prepareImage(kind, image, jobId, onOutput);
        if (!prepared.dockerExtension) {
          installed = await installPrepared(prepared, ask, jobId, onOutput);
          return;
        }
        // A Docker Desktop extension: the image is pulled, so its own install is quick.
        onOutput(t("installedExtension.install.docker.found", "It's a Docker Desktop extension. Installing it as one."));
        const docker = await extApi.prepare(kind, image, jobId, onOutput);
        const ext = docker.extension;
        const source = <span className="mono">{ext.image}</span>;
        const ok = await confirm({
          title: docker.replaces
            ? t("installedExtension.install.docker.title.update", "Update {{name}}?", { name: ext.title })
            : t("installedExtension.install.docker.title.install", "Install {{name}}?", { name: ext.title }),
          body: (
            <>
              <p>
                {ext.vendor ? (
                  docker.replaces ? (
                    <T
                      id="installedExtension.install.docker.body.vendorReplaces"
                      message="{{vendor}}'s Docker Desktop extension, from {{image}}, replacing {{replaces}}."
                      values={{ vendor: ext.vendor, image: source, replaces: docker.replaces }}
                    />
                  ) : (
                    <T id="installedExtension.install.docker.body.vendor" message="{{vendor}}'s Docker Desktop extension, from {{image}}." values={{ vendor: ext.vendor, image: source }} />
                  )
                ) : docker.replaces ? (
                  <T id="installedExtension.install.docker.body.replaces" message="This Docker Desktop extension, from {{image}}, replacing {{replaces}}." values={{ image: source, replaces: docker.replaces }} />
                ) : (
                  <T id="installedExtension.install.docker.body.plain" message="This Docker Desktop extension, from {{image}}." values={{ image: source }} />
                )}
              </p>
              <ul className="extension-permissions">
                {permissionLines(docker.permissions, ext).map((line) => (
                  <li key={line}>{line}</li>
                ))}
              </ul>
            </>
          ),
          confirmLabel: docker.replaces ? t("installedExtension.install.docker.action.update", "Update") : t("installedExtension.install.docker.action.install", "Install"),
          tone: "primary",
        });
        if (!ok) {
          await extApi.discard(ext.id);
          throw { code: "cancelled", message: t("installedExtension.install.cancelled", "Not installed"), detail: null } satisfies EngineErrorPayload;
        }
        await extApi.install(ext.id, jobId, onOutput);
        await client.invalidateQueries({ queryKey: EXTENSIONS_KEY });
      },
      { title: t("installedExtension.install.image.done", "Installed {{image}}", { image }), action: openIt(() => installed), invalidate: ["images"], after: refresh },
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
  const t = useT();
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
            <span className="labs-chip stencil qext-chip" data-tone="dev" title={t("installedExtension.card.dev.title", "Installed from a folder: it loads again when its files change")}>
              {t("installedExtension.card.dev.label", "Dev")}
            </span>
          )}
          <span className="labs-chip stencil qext-chip" data-tone="kind">
            {/* i18n-ignore: a product name */}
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
      <span className="repo-card-desc">{m.description || <span className="subtle">{t("installedExtension.card.noDescription", "No description")}</span>}</span>
      <Fact icon={Blocks}>{contributionSummary(m)}</Fact>
      <span className="mono subtle truncate extension-image" translate="no" title={sourceText(ext.source)}>
        {sourceText(ext.source)}
      </span>
      <span className="extension-actions">
        {state === "review" && (
          <Button size="sm" variant="primary" onPress={() => void actions.reviewUpdate(ext)}>
            {t("installedExtension.card.reviewUpdate", "Review Update")}
          </Button>
        )}
        {ext.enabled && state !== "review" && (
          <Button size="sm" variant="primary" onPress={() => navigate(pageHref(m.id, m.contributes.pages[0]?.id))}>
            {t("installedExtension.card.open", "Open")}
          </Button>
        )}
        <Button size="sm" onPress={() => void actions.setEnabled(ext, !ext.enabled)}>
          {ext.enabled ? t("installedExtension.card.turnOff", "Turn Off") : t("installedExtension.card.turnOn", "Turn On")}
        </Button>
        <Button size="sm" variant="quiet" icon={Trash} onPress={() => void actions.remove(ext)}>
          {t("installedExtension.remove.action", "Remove")}
        </Button>
      </span>
    </article>
  );
}

/** Installing from a folder, beside the image field. */
export function FolderButton({ onPress }: { onPress: () => void }) {
  const t = useT();
  return (
    <Button icon={FolderOpen} onPress={onPress}>
      {t("installedExtension.folderButton", "Install from Folder…")}
    </Button>
  );
}
