import { autocompletion, type Completion } from "@codemirror/autocomplete";
import type { Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import type { EngineKind } from "./api";
import { imageHover, variableHover } from "./dockerfileCompletion/hover";
import { localSource } from "./dockerfileCompletion/local";
import { pathSource } from "./dockerfileCompletion/paths";
import { registrySource } from "./dockerfileCompletion/registry";
import { completionUi, reopen } from "./dockerfileCompletion/ui";
import { preferenceNow } from "./preferences";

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

/** When each editor's document last changed, so registries are asked 150 ms after the last keystroke. */
const edits = new WeakMap<EditorView, number>();
const lastEdit = (view: EditorView | undefined) => (view && edits.get(view)) || 0;

/** Everything completion adds to the editor: autocompletion with its keymap, and hovers on images. */
export function dockerfileCompletion(deps: CompletionDeps): Extension {
  const enabled = () => preferenceNow("imageSuggestions");
  return [
    autocompletion({
      override: [localSource(deps), pathSource(deps), registrySource({ engine: deps.engine, enabled, lastEdit })],
      activateOnCompletion: (completion: Completion) => reopen.has(completion),
      // Sources answer in well under a millisecond; a registry waits its own 150 ms. Shorter than
      // CodeMirror's 100 ms each, so the list is usable sooner while a registry is being asked.
      activateOnTypingDelay: 40,
      updateSyncTime: 40,
      icons: false,
      tooltipClass: () => "cm-df-completion",
    }),
    EditorView.updateListener.of((update) => {
      if (update.docChanged) edits.set(update.view, Date.now());
    }),
    imageHover({ engine: deps.engine, enabled }),
    variableHover,
    completionUi(),
  ];
}
