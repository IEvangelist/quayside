import { NoResults } from "./NoResults";
import { Keyboard } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Dialog, Heading, Link, Modal, ModalOverlay, RouterProvider } from "react-aria-components";
import { useHref, useLocation, useNavigate } from "react-router";
import { T, useT, type Translate } from "../lib/i18n";
import { helpKeys, shortcutKeys, shortcutList, useSingleKeys } from "../lib/shortcuts";
import { contextShortcuts, type ShortcutGroup } from "../lib/contextShortcuts";
import { Button, DialogBody, Kbd, SearchFilter } from "./ui";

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
  [/^\/builds\/dockerfile/, t("shortcutsSheet.where.dockerfile", "in the Dockerfile editor")],
  [/^\/diagnostics/, t("shortcutsSheet.where.diagnostics", "on Diagnostics")],
  [/^\/settings/, t("shortcutsSheet.where.settings", "on Settings")],
];

/** Every shortcut that works where you are, then the ones that work everywhere. */
export function ShortcutsSheet({ isOpen, onClose }: { isOpen: boolean; onClose: () => void }) {
  const t = useT();
  const location = useLocation();
  const navigate = useNavigate();
  const singleKeys = useSingleKeys();
  const [query, setQuery] = useState("");
  const where = titles(t).find(([pattern]) => pattern.test(location.pathname))?.[1];
  // A link in the sheet (Settings > Keyboard) opens another page, and the sheet closes behind it.
  const here = `${location.pathname}${location.search}`;
  const openedAt = useRef(here);
  useEffect(() => {
    if (isOpen && openedAt.current !== here) {
      onClose();
      setQuery("");
    }
    openedAt.current = here;
  }, [here, isOpen, onClose]);
  const toSettings = (text: ReactNode) => (
    <Link className="link" href="/settings?section=keyboard">
      {text}
    </Link>
  );

  const groups = useMemo<ShortcutGroup[]>(() => {
    const toItem = (s: (typeof shortcutList)[number]) => ({ label: s.label, keys: shortcutKeys(s, singleKeys) });
    const isNav = (id: string) => ["palette", "containers", "images", "volumes", "networks", "storage", "settings", "sidebar"].includes(id);
    const goTo: ShortcutGroup = { id: "goTo", title: t("shortcutsSheet.group.goTo", "Go to"), items: shortcutList.filter((s) => isNav(s.id)).map(toItem) };
    const actions: ShortcutGroup = { id: "anywhere", title: t("shortcutsSheet.group.anywhere", "Anywhere"), items: shortcutList.filter((s) => !isNav(s.id)).map(toItem) };
    const all = [...contextShortcuts(location.pathname, location.search, singleKeys), goTo, actions];
    const q = query.trim().toLowerCase();
    if (!q) return all;
    return all
      .map((g) => ({ ...g, items: g.items.filter((i) => i.label.toLowerCase().includes(q) || i.keys.join(" ").toLowerCase().includes(q)) }))
      .filter((g) => g.items.length > 0);
  }, [location.pathname, location.search, query, t, singleKeys]);

  return (
    // Mounted beside the app's routes rather than inside them, so its link gets the router here.
    <RouterProvider navigate={navigate} useHref={useHref}>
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
        <Modal className="modal modal-full">
          <Dialog className="dialog">
            <div className="dialog-header">
            <div className="shortcuts-head">
              <Keyboard size={18} className="subtle" aria-hidden="true" />
              <Heading slot="title" className="dialog-title">
                {t("shortcutsSheet.title", "Keyboard Shortcuts")}
              </Heading>
              {where && <span className="subtle shortcuts-where">{where}</span>}
            </div>
            <SearchFilter label={t("shortcutsSheet.search.label", "Search shortcuts")} value={query} onChange={setQuery} placeholder={t("shortcutsSheet.search.placeholder", "Search shortcuts…")} />
            </div>
            <DialogBody className="shortcuts-groups" tabIndex={0} role="region" aria-label={t("shortcutsSheet.groups", "Shortcuts")}>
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
            </DialogBody>
            <div className="dialog-actions">
              <span className="subtle shortcuts-hint">
                {singleKeys ? (
                  <T
                    id="shortcutsSheet.hintOn"
                    message="Press {{key}} anywhere to open this. Turn off single-key shortcuts in {{#settings}}Settings > Keyboard{{/settings}}."
                    values={{ key: <Kbd keys={helpKeys(true)} />, settings: toSettings }}
                  />
                ) : (
                  <T
                    id="shortcutsSheet.hintOff"
                    message="Press {{key}} anywhere to open this. Single-key shortcuts are off in {{#settings}}Settings > Keyboard{{/settings}}."
                    values={{ key: <Kbd keys={helpKeys(false)} />, settings: toSettings }}
                  />
                )}
              </span>
              <Button slot="close" onPress={onClose}>
                {t("shortcutsSheet.close", "Close")}
              </Button>
            </div>
          </Dialog>
        </Modal>
      </ModalOverlay>
    </RouterProvider>
  );
}
