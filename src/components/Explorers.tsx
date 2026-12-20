import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Ellipsis, ExternalLink, Trash } from "lucide-react";
import { lazy, Suspense, useState } from "react";
import { Button as AriaButton } from "react-aria-components";
import { api, type Explorer, type ExplorerKind, type ExploreTarget } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { useUi } from "../lib/ui";
import { ActionMenu, type MenuAction } from "./ui";

const ExplorerTerminal = lazy(() => import("./ExplorerTerminal"));

const ABOUT: Record<ExplorerKind, { name: string; what: string }> = {
  dive: { name: "Dive", what: "Alex Goodman's open source layer explorer" },
  dredge: { name: "Dredge", what: "Matt Thalman's open source image and registry explorer" },
};

/** Which of Dive and Dredge can open this image, and what choosing each does. */
export function explorerActions(list: Explorer[], remote: boolean): MenuAction[] {
  const actions: MenuAction[] = [];
  for (const e of list) {
    const { name } = ABOUT[e.kind];
    if (remote ? e.kind !== "dredge" : !e.opensLocal) {
      // Dredge can't reach every engine's images; say so rather than hide it from people looking for it.
      if (!remote && e.kind === "dredge") actions.push({ id: `open:${e.kind}`, label: `Open in ${name}`, icon: ExternalLink, disabled: true, hint: "Docker Engine only" });
      continue;
    }
    if (e.path) actions.push({ id: `open:${e.kind}`, label: `Open in ${name}`, icon: ExternalLink, hint: e.version ?? undefined });
    else if (e.pinned) actions.push({ id: `get:${e.kind}`, label: `Open in ${name}…`, icon: ExternalLink, hint: "Download" });
    else actions.push({ id: `open:${e.kind}`, label: `Open in ${name}`, icon: ExternalLink, disabled: true, hint: "Not installed" });
  }
  for (const e of list.filter((x) => x.managed)) actions.push({ id: `remove:${e.kind}`, label: `Remove Quayside's ${ABOUT[e.kind].name}`, icon: Trash, separatorBefore: !actions.some((a) => a.id.startsWith("remove:")) });
  return actions;
}

/** Open the image in Dive or Dredge, for people who use them. Neither is needed for anything else. */
export function ExploreMenu({ target }: { target: ExploreTarget }) {
  const engine = useActiveKind();
  const remote = target.imageId === null;
  const { runTask, notify } = useActivity();
  const { confirm } = useUi();
  const queryClient = useQueryClient();
  const [open, setOpen] = useState<ExplorerKind | null>(null);
  const explorers = useQuery({ queryKey: ["explorers", engine], queryFn: () => api.explorers(engine), staleTime: 5 * 60_000 });
  const actions = explorerActions(explorers.data ?? [], remote);
  if (actions.length === 0) return null;

  const get = async (kind: ExplorerKind) => {
    const { name, what } = ABOUT[kind];
    const version = explorers.data?.find((e) => e.kind === kind)?.pinned;
    const ok = await confirm({
      title: `Get ${name}?`,
      body: `Quayside downloads ${name} ${version}, ${what}, from its official GitHub release into Quayside's own folder, and checks it against the checksum the release publishes. Nothing is installed system-wide, and you can remove it from this menu.`,
      confirmLabel: `Download ${name}`,
      tone: "primary",
    });
    if (!ok) return;
    runTask(
      engine,
      `Get ${name}`,
      (id, onOutput) =>
        api.explorerInstall(kind, id, onOutput).then(async () => {
          await queryClient.invalidateQueries({ queryKey: ["explorers"] });
          setOpen(kind);
        }),
      { title: `${name} is ready`, invalidate: [] },
    );
  };

  const onAction = (id: string) => {
    const [verb, kind] = id.split(":") as ["open" | "get" | "remove", ExplorerKind];
    if (verb === "open") setOpen(kind);
    else if (verb === "get") void get(kind);
    else {
      void api.explorerUninstall(kind).then(
        () => void queryClient.invalidateQueries({ queryKey: ["explorers"] }),
        (e: { message: string }) => notify({ tone: "danger", title: `Couldn't remove ${ABOUT[kind].name}`, description: e.message }, "failure"),
      );
    }
  };

  return (
    <>
      <ActionMenu
        label="Open in another tool"
        actions={actions}
        onAction={onAction}
        trigger={
          <AriaButton className="btn btn-icon btn-quiet" aria-label="Open in another tool">
            <Ellipsis size={16} aria-hidden="true" />
          </AriaButton>
        }
      />
      {open && (
        <Suspense fallback={null}>
          <ExplorerTerminal explorer={open} target={target} onClose={() => setOpen(null)} />
        </Suspense>
      )}
    </>
  );
}
