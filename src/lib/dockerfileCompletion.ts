import type { Extension } from "@codemirror/state";
import type { EngineKind } from "./api";

/**
 * Completion for the Dockerfile editor (docs/specs/dockerfile-editor.md, "Completion"). The editor
 * adds this extension and never adds `autocompletion()` itself, so there's one configuration.
 */
export interface CompletionDeps {
  /** The engine whose images and sign-ins completion reads. */
  engine: () => EngineKind | null;
  /** The build folder, for COPY and ADD sources. Null for none. */
  context: () => string | null;
}

/** Everything completion adds to the editor: autocompletion with its keymap, and hovers on images. */
export function dockerfileCompletion(_deps: CompletionDeps): Extension {
  return [];
}
