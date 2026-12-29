import { useQueryClient } from "@tanstack/react-query";
import { FlaskConical, GitBranch, Network as NetworkIcon, SquareTerminal, Trash, TriangleExclamationPoint } from "lucide-react";
import { useNavigate } from "react-router";
import type { AppModel } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { useFeatures } from "../lib/features";
import { pluralize } from "../lib/format";
import { stackPorts, stacksApi, worktreeWithoutStack, type Stack } from "../lib/stacks";
import { useUi } from "../lib/ui";
import { CopyButton, Fact } from "./DetailLayout";
import { openPort } from "./status";
import { Banner, Button, IconButton } from "./ui";

/** WORKTREE, painted on an app that runs from a linked git worktree as a stack of its own. */
export function WorktreeChip() {
  return (
    <span className="labs-chip stencil worktree-chip" title="Runs from a git worktree as a stack of its own">
      Worktree
    </span>
  );
}

/** `web 3000 → 43000`: a port the compose file asks for, and the one the stack has. Spaces sit
 *  between the spans, so the name a screen reader hears is "web 3000 moved to 43000". */
function PortMove({ service, from, to }: { service: string; from: number; to: number }) {
  return (
    <span className="stack-port">
      <span translate="no">{service}</span> <span className="mono">{from}</span> <span aria-hidden="true">→</span>{" "}
      <span className="visually-hidden">moved to</span> <span className="mono">{to}</span>
    </span>
  );
}

/** A stack's second line in a list: its branch, then where each port moved. */
export function StackLine({ stack }: { stack: Stack }) {
  const ports = stackPorts(stack);
  return (
    <span className="build-context stack-line" title={stack.worktree} data-missing={stack.missing || undefined}>
      {stack.missing ? <TriangleExclamationPoint size={12} aria-hidden="true" /> : <GitBranch size={12} aria-hidden="true" />}
      <span translate="no">{stack.branch}</span>
      {stack.missing ? (
        <span>· its worktree is gone</span>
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
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { runTask, notify } = useActivity();
  const { confirm } = useUi();

  const remove = async (app: Pick<AppModel, "name" | "stack" | "volumes">) => {
    const stack = app.stack;
    if (!stack) return;
    const volumes = app.volumes.filter((v) => !v.external).map((v) => v.name);
    const ok = await confirm({
      title: `Remove ${app.name} and its volumes?`,
      body: (
        <>
          {stack.missing ? `Its worktree ${stack.worktree} is gone. ` : ""}
          Its containers and networks are deleted
          {volumes.length > 0 ? `, and its ${pluralize(volumes.length, "volume")} (${volumes.join(", ")}) with the data in them` : ""}. Quayside forgets the stack and its ports. The worktree's
          files stay. This can't be undone.
        </>
      ),
      confirmLabel: "Remove Stack and Its Volumes",
    });
    if (!ok) return;
    runTask(engine, `Remove ${app.name}`, (id, onOutput) => stacksApi.remove(engine, app.name, id, onOutput), {
      title: `Removed ${app.name}`,
      invalidate: ["apps", "containers", "networks", "volumes", "preflight", "mounts"],
      after: () => void queryClient.invalidateQueries({ queryKey: [engine, "apps"] }),
    });
  };

  const copyCommand = async (app: Pick<AppModel, "name" | "file">) => {
    if (!app.file) return;
    let command: string;
    try {
      command = (await stacksApi.override(app.file)).command;
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't write ${app.name}'s compose override`, description: (e as { message: string }).message }, "failure");
      return;
    }
    try {
      await navigator.clipboard.writeText(command);
      notify({ tone: "ok", title: "Copied the compose command", description: `Run it in a terminal to start ${app.name} with Docker Compose 2.24 or later.` }, "info");
    } catch {
      notify({ tone: "warn", title: "Couldn't copy the compose command", description: command }, "failure");
    }
  };

  return { remove, copyCommand };
}

/** The stack's Worktree tile on its app page: the branch and the repository, with the worktree's
 *  folder to copy. A function rather than a component, so `Facts` counts the tile it returns. */
export function worktreeFact(stack: Stack) {
  return (
    <Fact icon={GitBranch} label="Worktree" action={<CopyButton value={stack.worktree} label="Copy worktree path" />}>
      <span className="truncate fact-line" title={stack.worktree}>
        <span translate="no">{stack.branch}</span> <span className="subtle">in</span> <span translate="no">{stack.repoName}</span>
      </span>
    </Fact>
  );
}

/** The stack's Stack ports tile: where each port went, a running one opening in the browser. */
export function stackPortsFact(app: AppModel, stack: Stack, running: boolean) {
  const ports = stackPorts(stack);
  return (
    <Fact icon={NetworkIcon} label="Stack ports" wide action={app.file && !stack.missing ? <CopyComposeCommand app={app} /> : undefined}>
      {ports.length === 0 ? (
        <span className="subtle">No fixed host ports</span>
      ) : (
        <ul className="stack-ports" aria-label={`Ports ${app.name} moved`}>
          {ports.map((p) => {
            const url = `http://127.0.0.1:${p.host}`;
            const move = <PortMove service={p.service} from={p.requested} to={p.host} />;
            return (
              <li key={`${p.service}-${p.container}-${p.protocol}`}>
                {running && p.protocol === "tcp" ? (
                  <Button size="sm" variant="quiet" className="stack-port-open" onPress={() => openPort(url)}>
                    <span className="visually-hidden">Open</span> {move}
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
  const navigate = useNavigate();
  const actions = useStackActions();
  const features = useFeatures().data;
  const flag = features?.features.find((f) => f.id === "parallel-stacks");
  if (app.stack?.missing) {
    return (
      <Banner
        tone="warn"
        icon={TriangleExclamationPoint}
        title={`${app.name}'s worktree is gone`}
        actions={
          <Button size="sm" icon={Trash} onPress={() => void actions.remove(app)}>
            Remove Stack and Its Volumes…
          </Button>
        }
      >
        <span className="mono" translate="no">
          {app.stack.worktree}
        </span>{" "}
        isn't there anymore, so Quayside can't start {app.name} again. Its containers, networks and volumes stay on the engine until you remove them.
      </Banner>
    );
  }
  const offerable = flag && flag.shipped && !flag.hidden && !flag.on && !flag.lock && flag.available;
  if (worktreeWithoutStack(app) && offerable) {
    return (
      <Banner
        tone="info"
        icon={GitBranch}
        title={`${app.dir ?? "This folder"} is a git worktree`}
        actions={
          <Button size="sm" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=parallel-stacks")}>
            Turn On in Labs
          </Button>
        }
      >
        It runs as {app.name}, the name in its compose file, on the ports the file gives, so it can't run beside the main checkout of {app.git?.repoName}. Parallel
        stacks gives {app.git?.branch ?? "this worktree"} a name and ports of its own.
      </Banner>
    );
  }
  return null;
}

/** Copies the command a terminal runs a stack with, after writing its Compose override. */
export function CopyComposeCommand({ app }: { app: Pick<AppModel, "name" | "file"> }) {
  const actions = useStackActions();
  return <IconButton size="sm" icon={SquareTerminal} label={`Copy the compose command for ${app.name}`} tooltip="Copy Compose Command" onPress={() => void actions.copyCommand(app)} />;
}
