import { Puzzle } from "lucide-react";
import { lazy, Suspense } from "react";
import type { FrameContext, TabEntry } from "../../lib/quaysideExtensions";
import { SkeletonRows } from "../ui";

/** The frame loads with its tab, so pages whose extensions add nothing pay nothing. */
const ExtensionTab = lazy(() => import("./Frame"));

/** An extension's tab's accessible name: its title, and whose it is. */
export function extensionTabName(entry: TabEntry): string {
  return `${entry.tab.title}, from the ${entry.ext.manifest.name} extension`;
}

/** An extension's tab label: its title, marked as the extension's. The tab takes `extensionTabName` as its name. */
export function ExtensionTabLabel({ entry }: { entry: TabEntry }) {
  return (
    <span className="qext-tab" title={`From the ${entry.ext.manifest.name} extension`}>
      <Puzzle size={12} aria-hidden="true" />
      <span>{entry.tab.title}</span>
    </span>
  );
}

/** An extension's tab's panel, given what the page shows. */
export function ExtensionTabPanel({ entry, context }: { entry: TabEntry; context: FrameContext }) {
  return (
    <Suspense fallback={<SkeletonRows rows={4} label={`Loading ${entry.tab.title}`} />}>
      <ExtensionTab ext={entry.ext} tab={entry.tab.id} context={context} title={extensionTabName(entry)} />
    </Suspense>
  );
}
