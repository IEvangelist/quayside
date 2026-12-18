import { FlaskConical, X } from "lucide-react";
import { useEffect, useState } from "react";
import { OPEN_LAB_EVENT, POLISH, setPolish, togglePolish, usePolish } from "../lib/polish";
import { Button, IconButton, Kbd, SwitchControl } from "./ui";

/** A floating, non-modal panel for flipping candidate visual directions on and off. Ctrl+Alt+P. */
export function PolishLab() {
  const [open, setOpen] = useState(false);
  const active = usePolish();

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.altKey && e.key.toLowerCase() === "p") {
        e.preventDefault();
        setOpen((o) => !o);
      } else if (e.key === "Escape" && open && (e.target as HTMLElement | null)?.closest(".lab")) setOpen(false);
    };
    const onOpen = () => setOpen(true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener(OPEN_LAB_EVENT, onOpen);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener(OPEN_LAB_EVENT, onOpen);
    };
  }, [open]);

  if (!open) return null;
  return (
    <section className="lab" role="region" aria-labelledby="lab-title">
      <header className="lab-head">
        <FlaskConical size={16} aria-hidden="true" className="lab-icon" />
        <div className="lab-heading">
          <h2 id="lab-title">Polish Lab</h2>
          <p>Try directions live. Nothing here is permanent.</p>
        </div>
        <IconButton size="sm" icon={X} label="Close Polish Lab" onPress={() => setOpen(false)} />
      </header>
      <ul className="lab-list">
        {POLISH.map((p) => (
          <li key={p.id} className="lab-item">
            <div className="lab-text">
              <span className="lab-label">
                {p.label} <span className="lab-group">{p.group}</span>
              </span>
              <span className="lab-hint">{p.hint}</span>
            </div>
            <SwitchControl label={p.label} isSelected={active.includes(p.id)} onChange={(on) => togglePolish(p.id, on)} />
          </li>
        ))}
      </ul>
      <footer className="lab-foot">
        <span className="subtle">
          <Kbd keys={["Ctrl", "Alt", "P"]} /> to toggle
        </span>
        <span className="toolbar-spacer" />
        <Button size="sm" variant="quiet" isDisabled={active.length === 0} onPress={() => setPolish([])}>
          All Off
        </Button>
        <Button size="sm" isDisabled={active.length === POLISH.length} onPress={() => setPolish(POLISH.map((p) => p.id))}>
          All On
        </Button>
      </footer>
    </section>
  );
}
