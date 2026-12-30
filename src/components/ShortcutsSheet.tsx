import { NoResults } from "./NoResults";
import { Keyboard } from "lucide-react";
import { useMemo, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useLocation } from "react-router";
import { T, useT, type Translate } from "../lib/i18n";
import { contextShortcuts, shortcutList, type ShortcutGroup } from "../lib/shortcuts";
import { Button, Kbd, SearchFilter } from "./ui";

const titles = (t: Translate): [RegExp, string][] => [
  [/^\/containers\/./, t("shortcutsSheet.where.container", "on a container")],
  [/^\/containers/, t("shortcutsSheet.where.containers", "on Containers")],
  [/^\/images\/./, t("shortcutsSheet.where.image", "on an image")],
  [/^\/images/, t("shortcutsSheet.where.images", "on Images")],
  [/^\/volumes\/./, t("shortcutsSheet.where.volume", "on a volume")],
  [/^\/volumes/, t("shortcutsSheet.where.volumes", "on Volumes")],
  [/^\/networks\/./, t("shortcutsSheet.where.network", "on a network")],
  [/^\/networks/, t("shortcutsSheet.where.networks", "on Networks")],
  [/^\/storage/, t("shortcutsSheet.where.storage", "on Storage")],
  [/^\/diagnostics/, t("shortcutsSheet.where.diagnostics", "on Diagnostics")],
  [/^\/settings/, t("shortcutsSheet.where.settings", "on Settings")],
];

/** Every shortcut that works where you are, then the ones that work everywhere. */
export function ShortcutsSheet({ isOpen, onClose }: { isOpen: boolean; onClose: () => void }) {
  const t = useT();
  const location = useLocation();
  const [query, setQuery] = useState("");
  const where = titles(t).find(([pattern]) => pattern.test(location.pathname))?.[1];

  const groups = useMemo<ShortcutGroup[]>(() => {
    const toItem = (s: (typeof shortcutList)[number]) => ({ label: s.label, keys: s.keys });
    const isNav = (id: string) => ["palette", "containers", "images", "volumes", "networks", "storage", "settings", "sidebar"].includes(id);
    const goTo: ShortcutGroup = { id: "goTo", title: t("shortcutsSheet.group.goTo", "Go to"), items: shortcutList.filter((s) => isNav(s.id)).map(toItem) };
    const actions: ShortcutGroup = { id: "anywhere", title: t("shortcutsSheet.group.anywhere", "Anywhere"), items: shortcutList.filter((s) => !isNav(s.id)).map(toItem) };
    const all = [...contextShortcuts(location.pathname, location.search), goTo, actions];
    const q = query.trim().toLowerCase();
    if (!q) return all;
    return all
      .map((g) => ({ ...g, items: g.items.filter((i) => i.label.toLowerCase().includes(q) || i.keys.join(" ").toLowerCase().includes(q)) }))
      .filter((g) => g.items.length > 0);
  }, [location.pathname, location.search, query, t]);

  return (
    <ModalOverlay
      className="modal-overlay"
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) {
          onClose();
          setQuery("");
        }
      }}
      isDismissable
    >
      <Modal className="modal modal-wide shortcuts-modal">
        <Dialog className="dialog">
          <div className="shortcuts-head">
            <Keyboard size={18} className="subtle" aria-hidden="true" />
            <Heading slot="title" className="dialog-title">
              {t("shortcutsSheet.title", "Keyboard Shortcuts")}
            </Heading>
            {where && <span className="subtle shortcuts-where">{where}</span>}
          </div>
          <SearchFilter label={t("shortcutsSheet.search.label", "Search shortcuts")} value={query} onChange={setQuery} placeholder={t("shortcutsSheet.search.placeholder", "Search shortcuts…")} />
          <div className="shortcuts-groups" tabIndex={0} role="region" aria-label={t("shortcutsSheet.groups", "Shortcuts")}>
            {groups.length === 0 ? (
              <NoResults what="shortcuts" fact={query.trim() ? <T id="shortcutsSheet.noResults.query" message="No shortcuts match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("shortcutsSheet.noResults.filters", "No shortcuts match these filters.")} query={query} onClear={() => setQuery("")} clearLabel={t("shortcutsSheet.clearSearch", "Clear Search")} />
            ) : (
              groups.map((g) => (
                <section key={g.id} className="shortcuts-group" aria-labelledby={`shortcuts-group-${g.id}`}>
                  <h3 id={`shortcuts-group-${g.id}`} className="stencil shortcuts-group-title">
                    {g.title}
                  </h3>
                  <dl className="shortcuts-list">
                    {g.items.map((item) => (
                      <div key={`${item.label}-${item.keys.join("+")}`} className="shortcuts-row">
                        <dt>{item.label}</dt>
                        <dd>
                          <Kbd keys={item.keys} />
                        </dd>
                      </div>
                    ))}
                  </dl>
                </section>
              ))
            )}
          </div>
          <div className="dialog-actions">
            <span className="subtle shortcuts-hint">
              <T id="shortcutsSheet.hint" message="Press {{key}} anywhere to open this." values={{ key: <Kbd keys={["?"]} /> }} />
            </span>
            <Button slot="close" onPress={onClose}>
              {t("shortcutsSheet.close", "Close")}
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
