import type { ManagedUpdate } from "../lib/updates";
import { Snippet } from "./Snippet";

/**
 * The command that updates a Flatpak or Scoop copy, with a copy button. Only those copies show it,
 * so it loads on first use rather than with the window: the snippet brings syntax highlighting.
 */
export default function UpdateCommand({ managed }: { managed: ManagedUpdate }) {
  return managed.command ? <Snippet text={managed.command} lang={managed.shell} label="Copy Command" ariaLabel={`Command that updates Quayside with ${managed.by}`} /> : null;
}
