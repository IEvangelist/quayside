import { Keyboard } from "lucide-react";
import { useMemo, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useLocation } from "react-router";
import { contextShortcuts, shortcutList, type ShortcutGroup } from "../lib/shortcuts";
import { Button, Kbd, SearchFilter } from "./ui";

const titles: [RegExp, string][] = [
  [/^\/containers\/./, "a container"],
  [/^\/containers/, "Containers"],
  [/^\/images\/./, "an image"],
  [/^\/images/, "Images"],
  [/^\/volumes\/./, "a volume"],
  [/^\/volumes/, "Volumes"],
  [/^\/networks\/./, "a network"],
  [/^\/networks/, "Networks"],
  [/^\/storage/, "Storage"],
  [/^\/diagnostics/, "Diagnostics"],
  [/^\/settings/, "Settings"],
];

/** Every shortcut that works where you are, then the ones that work everywhere. */
export function ShortcutsSheet({ isOpen, onClose }: { isOpen: boolean; onClose: () => void }) {
  const location = useLocation();
  const [query, setQuery] = useState("");
  const where = titles.find(([pattern]) => pattern.test(location.pathname))?.[1];

  const groups = useMemo<ShortcutGroup[]>(() => {
    const everywhere: ShortcutGroup = { title: "Everywhere", items: shortcutList.map((s) => ({ label: s.label, keys: s.keys })) };
    const all = [...contextShortcuts(location.pathname, location.search), everywhere];
    const q = query.trim().toLowerCase();
    if (!q) return all;
    return all
      .map((g) => ({ ...g, items: g.items.filter((i) => i.label.toLowerCase().includes(q) || i.keys.join(" ").toLowerCase().includes(q)) }))
      .filter((g) => g.items.length > 0);
  }, [location.pathname, location.search, query]);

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
              Keyboard Shortcuts
            </Heading>
            {where && <span className="subtle shortcuts-where">on {where}</span>}
          </div>
          <SearchFilter label="Search shortcuts" value={query} onChange={setQuery} placeholder="Search shortcuts…" />
          <div className="shortcuts-groups" tabIndex={0} role="region" aria-label="Shortcuts">
            {groups.length === 0 ? (
              <p className="summary-empty">No shortcuts match “{query.trim()}”.</p>
            ) : (
              groups.map((g) => (
                <section key={g.title} className="shortcuts-group" aria-labelledby={`kbd-${g.title}`}>
                  <h3 id={`kbd-${g.title}`} className="stencil shortcuts-group-title">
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
              Press <Kbd keys={["?"]} /> anywhere to open this.
            </span>
            <Button slot="close" onPress={onClose}>
              Close
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
