import { useQueryClient } from "@tanstack/react-query";
import { FlaskConical, GitBranch, Network as NetworkIcon, SquareTerminal, Trash, TriangleExclamationPoint } from "lucide-react";
import { useNavigate } from "react-router";
import type { AppModel } from "../lib/api";
import { useActivity } from "../lib/activity";
import { appSubject } from "../lib/apps";
import { useActiveKind } from "../lib/engine";
import { useFeatures } from "../lib/features";
import { T, t as translate, useT, type Translate } from "../lib/i18n";
import { stackPorts, stacksApi, worktreeWithoutStack, type Stack } from "../lib/stacks";
import { useUi } from "../lib/ui";
import { CopyButton, Fact } from "./DetailLayout";
import { openPort } from "./status";
import { Banner, Button, IconButton } from "./ui";

/** WORKTREE, painted on an app that runs from a linked git worktree as a stack of its own. */
export function WorktreeChip() {
  const t = useT();
  return (
    <span className="labs-chip stencil worktree-chip" title={t("stackParts.chip.title", "Runs from a git worktree as a stack of its own")}>
      {t("stackParts.chip.label", "Worktree")}
    </span>
  );
}

/** `web 3000 → 43000`: a port the compose file asks for, and the one the stack has. Spaces sit
 *  between the spans, so the name a screen reader hears is "web 3000 moved to 43000". */
function PortMove({ service, from, to }: { service: string; from: number; to: number }) {
  return (
    <span className="stack-port">
      <T
        id="stackParts.port.move"
        message="{{service}} {{from}} {{arrow}} {{#hidden}}moved to{{/hidden}} {{to}}"
        values={{ service: <span translate="no">{service}</span>, from: <span className="mono">{from}</span>, arrow: <span aria-hidden="true">→</span>, hidden: (text) => <span className="visually-hidden">{text}</span>, to: <span className="mono">{to}</span> }}
      />
    </span>
  );
}

/** A stack's second line in a list: its branch, then where each port moved. */
export function StackLine({ stack }: { stack: Stack }) {
  const t = useT();
  const ports = stackPorts(stack);
  return (
    <span className="build-context stack-line" title={stack.worktree} data-missing={stack.missing || undefined}>
      {stack.missing ? <TriangleExclamationPoint size={12} aria-hidden="true" /> : <GitBranch size={12} aria-hidden="true" />}
      <span translate="no">{stack.branch}</span>
      {stack.missing ? (
        <span>· {t("stackParts.line.gone", "its worktree is gone")}</span>
      ) : (
        ports.map((p) => (
          <span key={`${p.service}-${p.container}-${p.protocol}`} className="stack-line-port">
            <span aria-hidden="true">·</span> <PortMove service={p.service} from={p.requested} to={p.host} />
          </span>
        ))
      )}
    </span>
  );
}

/** The main checkout's line in a repository's bay: its branch and folder. */
export function CheckoutLine({ app }: { app: AppModel }) {
  return (
    <span className="build-context stack-line" title={app.file ?? app.dir ?? undefined}>
      <GitBranch size={12} aria-hidden="true" />
      <span translate="no">{app.git?.branch ?? "main"}</span>
      <span aria-hidden="true">·</span>
      <span className="mono stack-line-path" translate="no">
        {app.dir}
      </span>
    </span>
  );
}

/** Removing a stack with its volumes, and copying the command that runs it from a terminal. */
export function useStackActions() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { runTask, notify } = useActivity();
  const { confirm } = useUi();

  const remove = async (app: Pick<AppModel, "name" | "stack" | "volumes">) => {
    const stack = app.stack;
    if (!stack) return;
    const volumes = app.volumes.filter((v) => !v.external).map((v) => v.name);
    const ok = await confirm({
      title: t("stackParts.remove.title", "Remove {{name}} and its volumes?", { name: app.name }),
      body: (
        <>
          {stack.missing ? `${t("stackParts.remove.gone", "Its worktree {{worktree}} is gone.", { worktree: stack.worktree })} ` : ""}
          {volumes.length > 0
            ? t("stackParts.remove.deletedVolumes", { one: "Its containers and networks are deleted, and its {{count}} volume ({{volumes}}) with the data in them.", other: "Its containers and networks are deleted, and its {{count}} volumes ({{volumes}}) with the data in them." }, { count: volumes.length, volumes: volumes.join(", ") })
            : t("stackParts.remove.deleted", "Its containers and networks are deleted.")}{" "}
          {t("stackParts.remove.body", "Quayside forgets the stack and its ports. The worktree's files stay. This can't be undone.")}
        </>
      ),
      confirmLabel: t("stackParts.remove.confirm", "Remove Stack and Its Volumes"),
    });
    if (!ok) return;
    runTask(
      engine,
      t("stackParts.remove.job", "Remove {{name}}", { name: app.name }),
      (id, onOutput) => stacksApi.remove(engine, app.name, id, onOutput),
      {
        title: t("stackParts.remove.done", "Removed {{name}}", { name: app.name }),
        invalidate: ["apps", "containers", "networks", "volumes", "preflight", "mounts"],
        after: () => void queryClient.invalidateQueries({ queryKey: [engine, "apps"] }),
      },
      // The app's lamp says Remove… while it goes, as when Apps removes it.
      { of: appSubject(app.name), action: "down" },
    );
  };

  const copyCommand = async (app: Pick<AppModel, "name" | "file">) => {
    if (!app.file) return;
    let command: string;
    try {
      command = (await stacksApi.override(app.file)).command;
    } catch (e) {
      notify({ tone: "danger", title: t("stackParts.copy.overrideFailed", "Couldn't write {{name}}'s compose override", { name: app.name }), description: (e as { message: string }).message }, "failure");
      return;
    }
    try {
      await navigator.clipboard.writeText(command);
      notify({ tone: "ok", title: t("stackParts.copy.done", "Copied the compose command"), description: t("stackParts.copy.doneHint", "Run it in a terminal to start {{name}} with Docker Compose 2.24 or later.", { name: app.name }) }, "info");
    } catch {
      notify({ tone: "warn", title: t("stackParts.copy.failed", "Couldn't copy the compose command"), description: command }, "failure");
    }
  };

  return { remove, copyCommand };
}

/** The stack's Worktree tile on its app page: the branch and the repository, with the worktree's
 *  folder to copy. A function rather than a component, so `Facts` counts the tile it returns. */
export function worktreeFact(stack: Stack, t: Translate = translate) {
  return (
    <Fact icon={GitBranch} label={t("stackParts.fact.worktree", "Worktree")} action={<CopyButton value={stack.worktree} label={t("stackParts.fact.copyWorktree", "Copy worktree path")} />}>
      <span className="truncate fact-line" title={stack.worktree}>
        <T
          id="stackParts.fact.where"
          message="{{branch}} {{#muted}}in{{/muted}} {{repo}}"
          values={{ branch: <span translate="no">{stack.branch}</span>, muted: (text) => <span className="subtle">{text}</span>, repo: <span translate="no">{stack.repoName}</span> }}
        />
      </span>
    </Fact>
  );
}

/** The stack's Stack ports tile: where each port went, a running one opening in the browser. */
export function stackPortsFact(app: AppModel, stack: Stack, running: boolean, t: Translate = translate) {
  const ports = stackPorts(stack);
  return (
    <Fact icon={NetworkIcon} label={t("stackParts.fact.ports", "Stack ports")} wide action={app.file && !stack.missing ? <CopyComposeCommand app={app} /> : undefined}>
      {ports.length === 0 ? (
        <span className="subtle">{t("stackParts.fact.noPorts", "No fixed host ports")}</span>
      ) : (
        <ul className="stack-ports" aria-label={t("stackParts.fact.portsLabel", "Ports {{name}} moved", { name: app.name })}>
          {ports.map((p) => {
            const url = `http://127.0.0.1:${p.host}`;
            const move = <PortMove service={p.service} from={p.requested} to={p.host} />;
            return (
              <li key={`${p.service}-${p.container}-${p.protocol}`}>
                {running && p.protocol === "tcp" ? (
                  <Button size="sm" variant="quiet" className="stack-port-open" onPress={() => openPort(url)}>
                    <T id="stackParts.fact.open" message="{{#hidden}}Open{{/hidden}} {{move}}" values={{ hidden: (text) => <span className="visually-hidden">{text}</span>, move }} />
                  </Button>
                ) : (
                  <span className="stack-port-static">{move}</span>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </Fact>
  );
}

/** What an app page says about a stack before its facts: a worktree that's gone, or a worktree that could be a stack. */
export function StackBanners({ app }: { app: AppModel }) {
  const t = useT();
  const navigate = useNavigate();
  const actions = useStackActions();
  const features = useFeatures().data;
  const flag = features?.features.find((f) => f.id === "parallel-stacks");
  if (app.stack?.missing) {
    return (
      <Banner
        tone="warn"
        icon={TriangleExclamationPoint}
        title={t("stackParts.banner.goneTitle", "{{name}}'s worktree is gone", { name: app.name })}
        actions={
          <Button size="sm" icon={Trash} onPress={() => void actions.remove(app)}>
            {t("stackParts.banner.remove", "Remove Stack and Its Volumes…")}
          </Button>
        }
      >
        <T
          id="stackParts.banner.goneBody"
          message="{{worktree}} isn't there anymore, so Quayside can't start {{name}} again. Its containers, networks and volumes stay on the engine until you remove them."
          values={{
            worktree: (
              <span className="mono" translate="no">
                {app.stack.worktree}
              </span>
            ),
            name: app.name,
          }}
        />
      </Banner>
    );
  }
  const offerable = flag && flag.shipped && !flag.hidden && !flag.on && !flag.lock && flag.available;
  if (worktreeWithoutStack(app) && offerable) {
    return (
      <Banner
        tone="info"
        icon={GitBranch}
        title={app.dir != null ? t("stackParts.banner.worktreeTitle", "{{dir}} is a git worktree", { dir: app.dir }) : t("stackParts.banner.folderTitle", "This folder is a git worktree")}
        actions={
          <Button size="sm" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=parallel-stacks")}>
            {t("stackParts.banner.turnOn", "Turn On in Labs")}
          </Button>
        }
      >
        {app.git?.branch != null
          ? t("stackParts.banner.offer", "It runs as {{name}}, the name in its compose file, on the ports the file gives, so it can't run beside the main checkout of {{repo}}. Parallel stacks gives {{branch}} a name and ports of its own.", { name: app.name, repo: app.git.repoName, branch: app.git.branch })
          : t("stackParts.banner.offerWorktree", "It runs as {{name}}, the name in its compose file, on the ports the file gives, so it can't run beside the main checkout of {{repo}}. Parallel stacks gives this worktree a name and ports of its own.", { name: app.name, repo: app.git?.repoName ?? "" })}
      </Banner>
    );
  }
  return null;
}

/** Copies the command a terminal runs a stack with, after writing its Compose override. */
export function CopyComposeCommand({ app }: { app: Pick<AppModel, "name" | "file"> }) {
  const t = useT();
  const actions = useStackActions();
  return <IconButton size="sm" icon={SquareTerminal} label={t("stackParts.copy.label", "Copy the compose command for {{name}}", { name: app.name })} tooltip={t("stackParts.copy.tooltip", "Copy Compose Command")} onPress={() => void actions.copyCommand(app)} />;
}
