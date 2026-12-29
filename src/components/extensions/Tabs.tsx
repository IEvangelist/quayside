import { Puzzle } from "lucide-react";
import { lazy, Suspense } from "react";
import { t, useT } from "../../lib/i18n";
import type { FrameContext, TabEntry } from "../../lib/quaysideExtensions";
import { SkeletonRows } from "../ui";

/** The frame loads with its tab, so pages whose extensions add nothing pay nothing. */
const ExtensionTab = lazy(() => import("./Frame"));

/** An extension's tab's accessible name: its title, and whose it is. */
export function extensionTabName(entry: TabEntry): string {
  return t("extensionTabs.name", "{{title}}, from the {{name}} extension", { title: entry.tab.title, name: entry.ext.manifest.name });
}

/** An extension's tab label: its title, marked as the extension's. The tab takes `extensionTabName` as its name. */
export function ExtensionTabLabel({ entry }: { entry: TabEntry }) {
  const t = useT();
  return (
    <span className="qext-tab" title={t("extensionTabs.label.title", "From the {{name}} extension", { name: entry.ext.manifest.name })}>
      <Puzzle size={12} aria-hidden="true" />
      <span>{entry.tab.title}</span>
    </span>
  );
}

/** An extension's tab's panel, given what the page shows. */
export function ExtensionTabPanel({ entry, context }: { entry: TabEntry; context: FrameContext }) {
  const t = useT();
  return (
    <Suspense fallback={<SkeletonRows rows={4} label={t("extensionTabs.loading", "Loading {{title}}", { title: entry.tab.title })} />}>
      <ExtensionTab ext={entry.ext} tab={entry.tab.id} context={context} title={extensionTabName(entry)} />
    </Suspense>
  );
}
